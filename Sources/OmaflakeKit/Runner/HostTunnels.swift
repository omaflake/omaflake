// SPDX-License-Identifier: AGPL-3.0-or-later
import Foundation

/// Tunnels from this Mac into a macOS guest (plan B224): `omaf-runner run` listens on the Mac's 127.0.0.1:<port> and
/// passes each connection on to the guest's NAT address (`to`, "192.168.64.5:5432"); the guest's agent relays it to
/// its localhost where the service listens there only. The core sends the whole list (control command `tunnels`):
/// listeners of ports no longer in it close, new ones open. Plain POSIX sockets, a thread per listener and two per
/// connection – a few tunnels with a handful of connections.
public final class HostTunnels: @unchecked Sendable {
    private let lock = NSLock()
    /// port → (its target now, the listener's stop flag)
    private var listening: [Int: Listener] = [:]
    private let log: @Sendable (String) -> Void

    final class Listener: @unchecked Sendable {
        let lock = NSLock()
        var to: String
        var stopped = false
        init(to: String) { self.to = to }
        var target: String? { lock.withLock { stopped ? nil : to } }
    }

    public init(log: @escaping @Sendable (String) -> Void = { _ in }) { self.log = log }

    /// Takes the whole list; answers each port's state ("open", or why not)
    @discardableResult
    public func set(_ list: [AgentForward]) -> [String: String] {
        lock.withLock {
            var answer: [String: String] = [:]
            let wanted = Dictionary(list.map { ($0.port, $0.to) }, uniquingKeysWith: { a, _ in a })
            for (port, l) in listening where wanted[port] == nil {
                l.lock.withLock { l.stopped = true }
                listening[port] = nil
                Self.wake(port)
                log("tunnel: localhost:\(port) closed")
            }
            for (port, to) in wanted.sorted(by: { $0.key < $1.key }) {
                if let l = listening[port] {
                    l.lock.withLock { l.to = to }
                    answer["\(port)"] = "open"
                    continue
                }
                switch Self.listen(port) {
                case .success(let fd):
                    let l = Listener(to: to)
                    listening[port] = l
                    let log = self.log
                    Thread.detachNewThread { Self.serve(fd, port: port, listener: l, log: log) }
                    log("tunnel: localhost:\(port) → \(to)")
                    answer["\(port)"] = "open"
                case .failure(let e):
                    log("tunnel: localhost:\(port): \(e.text)")
                    answer["\(port)"] = e.text
                }
            }
            return answer
        }
    }

    /// The ports listened on now (tests)
    public var ports: [Int] { lock.withLock { listening.keys.sorted() } }

    struct Failure: Error { let text: String }

    static func listen(_ port: Int) -> Result<Int32, Failure> {
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { return .failure(Failure(text: String(cString: strerror(errno)))) }
        var one: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, socklen_t(MemoryLayout<Int32>.size))
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &one, socklen_t(MemoryLayout<Int32>.size))
        var addr = loopback(port)
        let bound = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) }
        }
        guard bound == 0, Darwin.listen(fd, 64) == 0 else {
            let text = errno == EADDRINUSE ? "port \(port) is taken on this Mac" : String(cString: strerror(errno))
            close(fd)
            return .failure(Failure(text: text))
        }
        return .success(fd)
    }

    static func loopback(_ port: Int) -> sockaddr_in {
        var a = sockaddr_in()
        a.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        a.sin_family = sa_family_t(AF_INET)
        a.sin_port = in_port_t(UInt16(port).bigEndian)
        a.sin_addr.s_addr = inet_addr("127.0.0.1")
        return a
    }

    /// Wakes a listener's accept, so it sees its stop flag and closes
    static func wake(_ port: Int) {
        if let fd = try? connect(to: "127.0.0.1:\(port)") { close(fd) }
    }

    static func serve(_ fd: Int32, port: Int, listener: Listener, log: @escaping @Sendable (String) -> Void) {
        defer { close(fd) }
        while true {
            let client = accept(fd, nil, nil)
            if client < 0 {
                if errno == EINTR || errno == ECONNABORTED { continue }
                return
            }
            guard let to = listener.target else { close(client); return }
            Thread.detachNewThread {
                do {
                    let server = try connect(to: to)
                    pass(client, server)
                } catch {
                    close(client)
                    log("tunnel: localhost:\(port) → \(to): \((error as? Failure)?.text ?? "\(error)")")
                }
            }
        }
    }

    /// A TCP connection to "<IPv4>:<port>"
    static func connect(to: String) throws -> Int32 {
        guard let colon = to.lastIndex(of: ":"), let port = Int(to[to.index(after: colon)...]) else {
            throw Failure(text: "no address: \(to)")
        }
        var addr = loopback(port)
        guard inet_pton(AF_INET, String(to[..<colon]), &addr.sin_addr) == 1 else { throw Failure(text: "no IPv4 address: \(to)") }
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { throw Failure(text: String(cString: strerror(errno))) }
        var one: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &one, socklen_t(MemoryLayout<Int32>.size))
        let made = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) }
        }
        guard made == 0 else {
            let text = String(cString: strerror(errno))
            close(fd)
            throw Failure(text: text)
        }
        return fd
    }

    /// Both ways until either side ends; closes both
    static func pass(_ a: Int32, _ b: Int32) {
        let done = DispatchGroup()
        done.enter()
        Thread.detachNewThread { copy(from: a, to: b); done.leave() }
        copy(from: b, to: a)
        done.wait()
        close(a)
        close(b)
    }

    static func copy(from: Int32, to: Int32) {
        var buf = [UInt8](repeating: 0, count: 65536)
        outer: while true {
            let n = read(from, &buf, buf.count)
            if n < 0 && errno == EINTR { continue }
            if n <= 0 { break }
            var off = 0
            while off < n {
                let w = buf.withUnsafeBytes { write(to, $0.baseAddress! + off, n - off) }
                if w < 0 && errno == EINTR { continue }
                if w <= 0 { break outer }
                off += w
            }
        }
        shutdown(to, SHUT_WR)
        shutdown(from, SHUT_RD)
    }
}
