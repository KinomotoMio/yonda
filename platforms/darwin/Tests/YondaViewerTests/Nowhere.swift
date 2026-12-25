import Foundation

/// An address that refuses connections: its port was free a moment ago. Held on to without
/// listening, macOS would leave a connection waiting instead. One of the low ports would not do. WebKit does not connect to those,
/// and that of macOS 26 shows an empty page instead of saying so.
enum Nowhere {
    static let address: URL = {
        let socket = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        defer { close(socket) }
        var address = sockaddr_in()
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        var length = socklen_t(MemoryLayout<sockaddr_in>.size)
        let isBound = withUnsafeMutablePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(socket, $0, length) == 0 && getsockname(socket, $0, &length) == 0
            }
        }
        precondition(isBound, "no port to be had")
        return URL(string: "http://127.0.0.1:\(UInt16(bigEndian: address.sin_port))/")!
    }()
}
