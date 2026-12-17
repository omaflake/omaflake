// SPDX-License-Identifier: AGPL-3.0-or-later
import AVFoundation
import Darwin
import Foundation
import Virtualization

/// omaflake Sound (plan B209): the sound of a macOS guest past Virtualization.framework's sound device, which
/// reaches the Mac ~0.8 s late (measured). The guest's CoreAudio plug-in "omaflake Sound" (nix/modules/omaflake-sound)
/// connects to the VM's vsock port 47200 and sends what apps play, one packet per IO cycle; this plays it on the
/// Mac's default output through a jitter buffer of `targetMs`.
///
/// Stream (little-endian), guest → Mac: packets of a 28-byte header – magic "Sama" (0x6f6d6153), seq u32,
/// sample time u64, the guest's host time u64, frames u16, channels u16 – then frames × channels int16.
/// Mac → guest, once after the connection: magic "Lamo" (0x6f6d614c) u32 and the latency the Mac adds, in frames u32
/// – the plug-in reports it, so players keep picture and sound together.
/// Microphone (when the VM has it): the guest sends a header with magic "Iamo" (0x6f6d6149), frames 0 and seq 1 when
/// apps start reading its input, 0 when they stop; meanwhile `MicrophoneCapture` sends the Mac's default input as
/// packets of the same header with magic "Mamo" (0x6f6d614d). The Mac's microphone is open only then.
final class SoundBridge: NSObject, VZVirtioSocketListenerDelegate, @unchecked Sendable {
    static let port: UInt32 = 47200
    static let rate = 48000.0
    static let channels = 2
    static let targetMs = 20.0
    static let headerSize = 28
    static let packetMagic: UInt32 = 0x6f6d6153
    static let latencyMagic: UInt32 = 0x6f6d614c
    static let inputMagic: UInt32 = 0x6f6d6149
    static let micMagic: UInt32 = 0x6f6d614d

    private let listener = VZVirtioSocketListener()
    private let log: (String) -> Void
    private let player: SoundPlayer
    /// The connection in use (kept: closing it closes its socket); a new one – coreaudiod restarted – replaces it
    private var connection: VZVirtioSocketConnection?
    private var generation = 0
    /// The Mac's microphone for the guest, when the VM has it
    private let microphone: Bool

    init?(microphone: Bool, log: @escaping (String) -> Void) {
        self.log = log
        self.microphone = microphone
        do { player = try SoundPlayer(targetFrames: Int(Self.targetMs / 1000 * Self.rate)) } catch {
            log("omaflake Sound: no output on the Mac: \(error)")
            return nil
        }
        super.init()
        listener.delegate = self
    }

    /// On the VM's queue (the main queue), after the VM was created with a socket device
    @MainActor
    func attach(_ vm: VZVirtualMachine) {
        guard let device = vm.socketDevices.first as? VZVirtioSocketDevice else {
            return log("omaflake Sound: the VM has no socket device")
        }
        device.setSocketListener(listener, forPort: Self.port)
        log("omaflake Sound: listening on vsock port \(Self.port), \(player.latencyFrames) frames to the Mac's ears")
    }

    func listener(_ listener: VZVirtioSocketListener, shouldAcceptNewConnection connection: VZVirtioSocketConnection,
                  from socketDevice: VZVirtioSocketDevice) -> Bool {
        let fd = dup(connection.fileDescriptor)
        guard fd >= 0 else { return false }
        self.connection = connection   // on the VM's queue, as every call of this delegate
        generation += 1
        let mine = generation
        log("omaflake Sound: the guest connected")
        var hello: (UInt32, UInt32) = (Self.latencyMagic, UInt32(player.latencyFrames))
        _ = withUnsafeBytes(of: &hello) { write(fd, $0.baseAddress!, 8) }
        Thread.detachNewThread { [weak self] in
            let mic = MicrophoneCapture(fd: fd, log: { [weak self] text in self?.log(text) })
            self?.read(fd, mic: mic)
            mic.stop()
            close(fd)
            DispatchQueue.main.async { [weak self] in
                guard let self, self.generation == mine else { return }
                self.connection = nil
                self.log("omaflake Sound: the guest disconnected")
            }
        }
        return true
    }

    /// Reads packets until the guest closes or sends something else
    private func read(_ fd: Int32, mic: MicrophoneCapture) {
        var header = [UInt8](repeating: 0, count: Self.headerSize)
        var samples = [Int16](repeating: 0, count: 4096 * Self.channels)
        while true {
            guard readFully(fd, &header, Self.headerSize) else { return }
            let (magic, seq, frames, channels) = header.withUnsafeBytes {
                ($0.loadUnaligned(fromByteOffset: 0, as: UInt32.self),
                 $0.loadUnaligned(fromByteOffset: 4, as: UInt32.self),
                 Int($0.loadUnaligned(fromByteOffset: 24, as: UInt16.self)),
                 Int($0.loadUnaligned(fromByteOffset: 26, as: UInt16.self)))
            }
            if magic == Self.inputMagic && frames == 0 {
                if seq == 1 && microphone { mic.start() } else { mic.stop() }
                continue
            }
            guard magic == Self.packetMagic, channels == Self.channels, frames <= 4096 else {
                log("omaflake Sound: unexpected data from the guest – connection closed")
                return
            }
            let ok = samples.withUnsafeMutableBytes { readFully(fd, $0.baseAddress!, frames * channels * 2) }
            guard ok else { return }
            player.push(samples, frames: frames)
            // What the player did in the last minutes (plan B209: drift over long runs) – a line every 5 minutes
            if let line = player.report(every: 300) { log("omaflake Sound: \(line)") }
        }
    }

    private func readFully(_ fd: Int32, _ buf: UnsafeMutableRawPointer, _ count: Int) -> Bool {
        var off = 0
        while off < count {
            let n = Darwin.read(fd, buf + off, count - off)
            if n < 0 && errno == EINTR { continue }
            if n <= 0 { return false }
            off += n
        }
        return true
    }

    private func readFully(_ fd: Int32, _ buf: inout [UInt8], _ count: Int) -> Bool {
        buf.withUnsafeMutableBytes { readFully(fd, $0.baseAddress!, count) }
    }
}

/// Plays interleaved int16 frames on the Mac's default output, `targetFrames` behind the newest. One writer (the
/// connection's thread), one reader (the render thread), under a lock held for a copy only.
final class SoundPlayer: @unchecked Sendable {
    private let capacity = 48000 * 2          // 2 s of frames
    private let channels = SoundBridge.channels
    /// The buffer's target: `base`, grown by 10 ms after each time it ran empty (the guest paused longer than the
    /// buffer – no drift correction helps there), up to 3× `base`, and back by 5 ms after 30 s without (plan B209)
    private let base: Int
    private var target: Int
    private var maxTarget: Int { base * 3 }
    /// Frames played since the target last grew or shrank
    private var calm = 0
    /// Frames of silence since the buffer ran empty while playing, nil when it did not: only a stream that goes on
    /// within half a second grows the target – the end of a sound is no underrun
    private var emptyFor: Int?
    private let data: UnsafeMutablePointer<Float>
    private var written = 0, played = 0       // frames, only grow
    private var playing = false
    private let lock = NSLock()
    private let engine = AVAudioEngine()
    /// What the Mac adds after the guest's IO cycle: the buffer's target and the output's own latency
    private(set) var latencyFrames = 0

    init(targetFrames: Int) throws {
        base = targetFrames
        target = targetFrames
        data = .allocate(capacity: capacity * channels)
        data.initialize(repeating: 0, count: capacity * channels)
        let format = AVAudioFormat(standardFormatWithSampleRate: SoundBridge.rate,
                                   channels: AVAudioChannelCount(SoundBridge.channels))!
        let source = AVAudioSourceNode(format: format) { [unowned self] _, _, count, list -> OSStatus in
            self.render(UnsafeMutableAudioBufferListPointer(list), Int(count))
            return noErr
        }
        engine.attach(source)
        try engine.connectNode(source, to: engine.mainMixerNode, format: format)
        try engine.start()
        latencyFrames = targetFrames + Int(engine.outputNode.presentationLatency * SoundBridge.rate)
    }

    deinit {
        engine.stop()
        data.deallocate()
    }

    private var fill: Int { written - played }

    /// Counted since the last report: frames received and played, frames skipped and held for drift, dropped (far
    /// ahead), and how often the buffer ran empty while playing
    private var stats = (received: 0, played: 0, skipped: 0, held: 0, dropped: 0, silent: 0)
    /// The buffer's fill averaged over about a second (frames): drift shows in it, the jitter of the guest's packets
    /// does not – the instant fill right after a packet made the player skip while the guest was in fact slower and
    /// then run empty (plan B209, the hour's run)
    private var smoothed = 0.0
    private var reported = Date()

    /// A line about the last `every` seconds, or nil before they are over or when nothing came
    func report(every seconds: TimeInterval) -> String? {
        lock.lock(); defer { lock.unlock() }
        let now = Date()
        guard now.timeIntervalSince(reported) >= seconds else { return nil }
        let s = stats, span = now.timeIntervalSince(reported)
        stats = (0, 0, 0, 0, 0, 0)
        reported = now
        guard s.received > 0 else { return nil }
        let averaged = smoothed / SoundBridge.rate * 1000
        let drift = s.played > 0 ? Double(s.skipped - s.held) / Double(s.played) * 1e6 : 0
        return String(format: "%.0f s: %d frames in (%.1f Hz), buffer %.1f ms (averaged %.1f, target %.0f), drift %+.0f ppm (%d skipped, %d held), %d dropped, ran empty %d times",
                      span, s.received, Double(s.received) / span, Double(fill) / SoundBridge.rate * 1000, averaged,
                      Double(target) / SoundBridge.rate * 1000, drift, s.skipped, s.held, s.dropped, s.silent)
    }

    func push(_ samples: [Int16], frames: Int) {
        lock.lock(); defer { lock.unlock() }
        // far ahead (a burst, or the guest's clock faster for long): drop the oldest down to the target
        if fill + frames > target * 4 {
            stats.dropped += written + frames - target - played
            played = written + frames - target
        }
        stats.received += frames
        for i in 0..<frames * channels {
            data[(written * channels + i) % (capacity * channels)] = Float(samples[i]) / 32767
        }
        written += frames
    }

    private func render(_ buffers: UnsafeMutableAudioBufferListPointer, _ count: Int) {
        lock.lock(); defer { lock.unlock() }
        if !playing && fill >= target { playing = true; smoothed = Double(fill) }
        // ran empty and frames came again soon after: a larger buffer from now on, refilled before it plays again
        if !playing, let silent = emptyFor {
            if fill > 0 {
                if target < maxTarget { target = min(maxTarget, target + 480); calm = 0 }
                emptyFor = nil
            } else if silent + count >= 24000 {
                emptyFor = nil
            } else {
                emptyFor = silent + count
            }
        }
        // 30 s without running empty: 5 ms smaller again (the drift correction then plays the surplus away)
        if playing { calm += count }
        if target > base && calm >= 48000 * 30 { target = max(base, target - 240); calm = 0 }
        // ~1 s time constant at the usual 512-frame render calls (about 94 a second)
        smoothed += (Double(fill) - smoothed) * min(1, Double(count) / 48000)
        // drift: one frame more or less per render call while the averaged buffer is 10 ms off its target
        var skip = playing && smoothed > Double(target + 480) ? 1 : 0
        var hold = playing && smoothed < Double(target - 480) ? 1 : 0
        for i in 0..<count {
            if playing && fill > 0 {
                if skip > 0 && fill > 1 { played += 1; skip -= 1; stats.skipped += 1 }
                let at = (played % capacity) * channels
                for c in 0..<channels { buffers[c].mData!.assumingMemoryBound(to: Float.self)[i] = data[at + c] }
                if hold > 0 { hold -= 1; stats.held += 1 } else { played += 1; stats.played += 1 }
            } else {
                if playing { stats.silent += 1; emptyFor = 0 }
                playing = false
                for c in 0..<channels { buffers[c].mData!.assumingMemoryBound(to: Float.self)[i] = 0 }
            }
        }
    }
}

/// The Mac's default input for the guest's omaflake Sound, sent on the connection as 48 kHz stereo int16 packets
/// ("Mamo") – started and stopped by the guest, so the Mac's microphone is open only while an app in the guest reads.
/// An `AVAudioSinkNode` takes each IO cycle's frames (a tap hands over ~100 ms at once); a thread of its own converts
/// and sends them in packets the plug-in takes (at most `chunk` frames).
final class MicrophoneCapture: @unchecked Sendable {
    private let fd: Int32
    private let log: (String) -> Void
    private var engine: AVAudioEngine?
    private let lock = NSLock()
    private let wake = DispatchSemaphore(value: 0)
    /// Frames from the IO thread, one array per channel of the Mac's input
    private var pending: [[Float]] = []
    private var native: AVAudioFormat?
    private var running = false
    private var seq: UInt32 = 0
    private static let chunk = 480

    init(fd: Int32, log: @escaping (String) -> Void) {
        self.fd = fd
        self.log = log
    }

    func start() {
        lock.lock(); defer { lock.unlock() }
        guard engine == nil else { return }
        let engine = AVAudioEngine()
        let input = engine.inputNode
        let native = input.outputFormat(forBus: 0)
        guard native.sampleRate > 0, native.channelCount > 0 else { return log("omaflake Sound: no microphone on the Mac") }
        let channels = Int(native.channelCount)
        let sink = AVAudioSinkNode { [weak self] _, frames, list in
            guard let self else { return noErr }
            let buffers = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: list))
            self.lock.lock()
            if self.pending.count != channels { self.pending = Array(repeating: [], count: channels) }
            for c in 0..<min(channels, buffers.count) {
                guard let data = buffers[c].mData?.assumingMemoryBound(to: Float.self) else { continue }
                if self.pending[c].count < 48000 { self.pending[c].append(contentsOf: UnsafeBufferPointer(start: data, count: Int(frames))) }
            }
            self.lock.unlock()
            self.wake.signal()
            return noErr
        }
        engine.attach(sink)
        do { try engine.connectNode(input, to: sink, format: native); try engine.start() } catch { return log("omaflake Sound: the Mac's microphone did not start: \(error)") }
        self.engine = engine
        self.native = native
        pending = []
        running = true
        Thread.detachNewThread { [weak self] in self?.sendLoop(native: native) }
        log("omaflake Sound: microphone on (\(Int(native.sampleRate)) Hz, \(channels) channels)")
    }

    func stop() {
        lock.lock()
        guard let engine else { lock.unlock(); return }
        self.engine = nil
        running = false
        lock.unlock()
        engine.stop()
        wake.signal()
        log("omaflake Sound: microphone off")
    }

    private func sendLoop(native: AVAudioFormat) {
        let format = AVAudioFormat(standardFormatWithSampleRate: SoundBridge.rate,
                                   channels: AVAudioChannelCount(SoundBridge.channels))!
        let converter = native.sampleRate == format.sampleRate && native.channelCount == format.channelCount
            ? nil : AVAudioConverter(from: native, to: format)
        var out: [Float] = []   // interleaved stereo at 48 kHz, waiting to be sent
        while true {
            wake.wait()
            lock.lock()
            let run = running
            let taken = pending
            pending = pending.map { _ in [] }
            lock.unlock()
            if !run { return }
            guard let first = taken.first, !first.isEmpty else { continue }
            let frames = first.count
            if let converter {
                guard let buffer = AVAudioPCMBuffer(pcmFormat: native, frameCapacity: AVAudioFrameCount(frames)),
                      let into = AVAudioPCMBuffer(pcmFormat: format, frameCapacity:
                          AVAudioFrameCount(Double(frames) * format.sampleRate / native.sampleRate) + 32)
                else { continue }
                buffer.frameLength = AVAudioFrameCount(frames)
                for c in 0..<taken.count { taken[c].withUnsafeBufferPointer {
                    buffer.floatChannelData![c].update(from: $0.baseAddress!, count: frames) } }
                var given = false
                var error: NSError?
                converter.convert(to: into, error: &error) { _, status in
                    if given { status.pointee = .noDataNow; return nil }
                    given = true; status.pointee = .haveData; return buffer
                }
                let ch = into.floatChannelData!
                for i in 0..<Int(into.frameLength) { out.append(ch[0][i]); out.append(ch[min(1, Int(format.channelCount) - 1)][i]) }
            } else {
                for i in 0..<frames { out.append(taken[0][i]); out.append(taken[min(1, taken.count - 1)][i]) }
            }
            while out.count >= Self.chunk * 2 {
                if !send(Array(out[0..<(Self.chunk * 2)])) { return }
                out.removeFirst(Self.chunk * 2)
            }
        }
    }

    /// One packet; false when the connection ended (its reader stops the capture)
    private func send(_ samples: [Float]) -> Bool {
        let frames = samples.count / SoundBridge.channels
        var packet = [UInt8](repeating: 0, count: SoundBridge.headerSize + samples.count * 2)
        packet.withUnsafeMutableBytes { raw in
            raw.storeBytes(of: SoundBridge.micMagic, toByteOffset: 0, as: UInt32.self)
            raw.storeBytes(of: seq, toByteOffset: 4, as: UInt32.self)
            raw.storeBytes(of: UInt16(frames), toByteOffset: 24, as: UInt16.self)
            raw.storeBytes(of: UInt16(SoundBridge.channels), toByteOffset: 26, as: UInt16.self)
            for (i, v) in samples.enumerated() {
                raw.storeBytes(of: Int16(max(-1, min(1, v)) * 32767), toByteOffset: SoundBridge.headerSize + i * 2,
                               as: Int16.self)
            }
        }
        seq &+= 1
        var off = 0
        while off < packet.count {
            let n = packet.withUnsafeBytes { write(fd, $0.baseAddress! + off, packet.count - off) }
            if n < 0 && errno == EINTR { continue }
            if n <= 0 { return false }
            off += n
        }
        return true
    }
}
