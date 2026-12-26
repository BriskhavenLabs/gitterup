// A dedicated one-way channel for an offline guest. The message is a self-report,
// never permission to run a job or proof of the guest's identity.
import Darwin
import Foundation
import Virtualization

struct WorkspaceReply {
  private var bytes: [UInt8] = []
  var requireBuild = false

  /// Poll the connected descriptor without waiting. Return true for a complete
  /// success reply, false while pending, and throw on errors or invalid data.
  mutating func poll(_ descriptor: Int32) throws -> Bool {
    var buffer = [UInt8](repeating: 0, count: 5)
    let count = recv(descriptor, &buffer, buffer.count, MSG_DONTWAIT)
    if count < 0 && (errno == EAGAIN || errno == EINTR) { return false }
    guard count >= 0 && bytes.count + count <= 4 else {
      throw Failure("Invalid workspace reply.")
    }
    if count > 0 {
      bytes.append(contentsOf: buffer.prefix(count))
      return false
    }
    switch String(decoding: bytes, as: UTF8.self) {
    case "made": return true
    case "none", "okay":
      if requireBuild {
        throw Failure("Use the current probe and install Apple Command Line Tools inside the setup guest.")
      }
      return true
    case "fail": throw Failure("The guest could not compile or run the sample.")
    case "user": throw Failure("Check that the workspace account is a standard user.")
    case "disk": throw Failure("The guest could not create and remove a temporary workspace.")
    default: throw Failure("Invalid workspace reply.")
    }
  }
}

@MainActor
private final class Receiver: NSObject, @preconcurrency VZVirtioSocketListenerDelegate {
  var peer: VZVirtioSocketConnection?

  func listener(
    _ listener: VZVirtioSocketListener, shouldAcceptNewConnection connection: VZVirtioSocketConnection,
    from socketDevice: VZVirtioSocketDevice
  ) -> Bool {
    guard peer == nil else { return false }
    peer = connection
    return true
  }
}

/// Listen for one fixed status on this running guest's virtual socket. Returns
/// after a successful workspace check and, if requireBuild is true, a sample
/// build. Throws on timeout, stop, failed checks or invalid reply.
@MainActor
func verifyWorkspace(_ guest: VZVirtualMachine, requireBuild: Bool) async throws {
  guard let device = guest.socketDevices.first as? VZVirtioSocketDevice else {
    throw Failure("Guest communication is unavailable.")
  }
  let listener = VZVirtioSocketListener()
  let receiver = Receiver()
  listener.delegate = receiver
  device.setSocketListener(listener, forPort: 5789)
  defer {
    device.removeSocketListener(forPort: 5789)
    receiver.peer?.close()
  }
  var reply = WorkspaceReply()
  reply.requireBuild = requireBuild
  #if GUEST_LAB_TEST
    let timeout = 45
  #else
    let timeout = 120
  #endif
  let deadline = ContinuousClock.now.advanced(by: .seconds(timeout))
  while ContinuousClock.now < deadline {
    guard guest.state == .running else { throw Failure("The guest stopped before verification.") }
    if let peer = receiver.peer, try reply.poll(peer.fileDescriptor) { return }
    try await Task.sleep(for: .milliseconds(200))
  }
  throw Failure("No workspace reply. Check the guest installation and standard account.")
}
