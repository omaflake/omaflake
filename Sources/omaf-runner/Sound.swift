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
final class SoundBridge: NSObject, VZVirtioSocketListenerDelegate, @unchecked Sendable {
    static let port: UInt32 = 47200
    static let rate = 48000.0
    static let channels = 2
    static let targetMs = 20.0
    static let headerSize = 28
    static let packetMagic: UInt32 = 0x6f6d6153
    static let latencyMagic: UInt32 = 0x6f6d614c

    private let listener = VZVirtioSocketListener()
    private let log: (String) -> Void
    private let player: SoundPlayer
    /// The connection in use (kept: closing it closes its socket); a new one – coreaudiod restarted – replaces it
    private var connection: VZVirtioSocketConnection?
    private var generation = 0

    init?(log: @escaping (String) -> Void) {
        self.log = log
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
            self?.read(fd)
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
    private func read(_ fd: Int32) {
        var header = [UInt8](repeating: 0, count: Self.headerSize)
        var samples = [Int16](repeating: 0, count: 4096 * Self.channels)
        while true {
            guard readFully(fd, &header, Self.headerSize) else { return }
            let (magic, frames, channels) = header.withUnsafeBytes {
                ($0.loadUnaligned(fromByteOffset: 0, as: UInt32.self),
                 Int($0.loadUnaligned(fromByteOffset: 24, as: UInt16.self)),
                 Int($0.loadUnaligned(fromByteOffset: 26, as: UInt16.self)))
            }
            guard magic == Self.packetMagic, channels == Self.channels, frames <= 4096 else {
                log("omaflake Sound: unexpected data from the guest – connection closed")
                return
            }
            let ok = samples.withUnsafeMutableBytes { readFully(fd, $0.baseAddress!, frames * channels * 2) }
            guard ok else { return }
            player.push(samples, frames: frames)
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
    private let target: Int
    private let data: UnsafeMutablePointer<Float>
    private var written = 0, played = 0       // frames, only grow
    private var playing = false
    private let lock = NSLock()
    private let engine = AVAudioEngine()
    /// What the Mac adds after the guest's IO cycle: the buffer's target and the output's own latency
    private(set) var latencyFrames = 0

    init(targetFrames: Int) throws {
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
        engine.connect(source, to: engine.mainMixerNode, format: format)
        try engine.start()
        latencyFrames = targetFrames + Int(engine.outputNode.presentationLatency * SoundBridge.rate)
    }

    deinit {
        engine.stop()
        data.deallocate()
    }

    private var fill: Int { written - played }

    func push(_ samples: [Int16], frames: Int) {
        lock.lock(); defer { lock.unlock() }
        // far ahead (a burst, or the guest's clock faster for long): drop the oldest down to the target
        if fill + frames > target * 4 { played = written + frames - target }
        for i in 0..<frames * channels {
            data[(written * channels + i) % (capacity * channels)] = Float(samples[i]) / 32767
        }
        written += frames
    }

    private func render(_ buffers: UnsafeMutableAudioBufferListPointer, _ count: Int) {
        lock.lock(); defer { lock.unlock() }
        if !playing && fill >= target { playing = true }
        // drift: one frame more or less per render call while the buffer is 10 ms off its target
        var skip = playing && fill > target + 480 ? 1 : 0
        var hold = playing && fill < target - 480 ? 1 : 0
        for i in 0..<count {
            if playing && fill > 0 {
                if skip > 0 && fill > 1 { played += 1; skip -= 1 }
                let at = (played % capacity) * channels
                for c in 0..<channels { buffers[c].mData!.assumingMemoryBound(to: Float.self)[i] = data[at + c] }
                if hold > 0 { hold -= 1 } else { played += 1 }
            } else {
                playing = false
                for c in 0..<channels { buffers[c].mData!.assumingMemoryBound(to: Float.self)[i] = 0 }
            }
        }
    }
}
