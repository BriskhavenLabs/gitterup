// Interactive setup is separate from a disposable guest. It never runs project
// code, shares the host file system or signs in to a service automatically.
import AppKit
import Darwin
import Foundation
import Virtualization

private let identity = "machine-id"
private let stopped = "clean-shutdown"

private func validate(_ folder: URL) throws -> VZMacMachineIdentifier {
  var info = stat()
  guard lstat(folder.path, &info) == 0, info.st_mode & S_IFMT == S_IFDIR,
    info.st_uid == getuid(), info.st_mode & 0o077 == 0
  else {
    throw Failure("Create a private setup copy with prepare first.")
  }
  let expected = Set(parts + [identity])
  let actual = Set(try files.contentsOfDirectory(atPath: folder.path))
  guard actual == expected || actual == expected.union([stopped]) else {
    throw Failure("The setup copy is incomplete or contains unexpected files.")
  }
  for name in actual {
    let file = folder.appendingPathComponent(name)
    guard lstat(file.path, &info) == 0, info.st_mode & S_IFMT == S_IFREG,
      info.st_uid == getuid(), info.st_nlink == 1, info.st_mode & 0o077 == 0
    else {
      throw Failure("The setup copy must contain only private, regular files.")
    }
    try requireClosed(file)
  }
  let data = try Data(contentsOf: folder.appendingPathComponent(identity))
  guard let id = VZMacMachineIdentifier(dataRepresentation: data) else {
    throw Failure("Cannot read the setup guest identity.")
  }
  return id
}

/// Create a private, persistent copy from the installed base in root.
/// Returns nothing and refuses to replace any existing setup or staging data.
@MainActor
func prepareSetup(_ root: URL) throws {
  let folder = root.appendingPathComponent("setup")
  if files.fileExists(atPath: folder.path) {
    _ = try validate(folder)
    print("Existing setup copy preserved.")
    return
  }
  try checkSpace(root, 24)
  let staging = root.appendingPathComponent("preparing")
  try newFolder(staging)
  let base = root.appendingPathComponent("base")
  for part in parts {
    try clonePart(part, from: base, into: staging)
  }
  let id = VZMacMachineIdentifier()
  try id.dataRepresentation.write(
    to: staging.appendingPathComponent(identity), options: .withoutOverwriting)
  _ = try validate(staging)
  try files.moveItem(at: staging, to: folder)
  print("Private setup copy created. Use setup when ready to open the guest window.")
}

/// Return the setup directory under root only after a guest-initiated shutdown.
/// Reject incomplete setup, open files, changed identity or a missing shutdown record.
func preparedSource(_ root: URL) throws -> URL {
  let folder = root.appendingPathComponent("setup")
  let id = try validate(folder)
  let marker = folder.appendingPathComponent(stopped)
  guard files.fileExists(atPath: marker.path), try Data(contentsOf: marker) == id.dataRepresentation
  else {
    throw Failure("Open setup and shut down macOS from inside the guest before testing this copy.")
  }
  return folder
}

@MainActor
private final class SetupSession: NSObject, NSApplicationDelegate, NSWindowDelegate,
  @preconcurrency VZVirtualMachineDelegate
{
  let guest: VZVirtualMachine
  let window: NSWindow
  var failure: Error?
  var clean = false
  var forced = false

  init(guest: VZVirtualMachine) {
    self.guest = guest
    window = NSWindow(
      contentRect: NSRect(x: 0, y: 0, width: 1080, height: 675),
      styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false
    )
    super.init()
    window.title = "GitterUp · Offline Mac setup · Shut down inside the guest to save"
    window.isReleasedWhenClosed = false
    window.delegate = self
    let screen = VZVirtualMachineView(frame: window.contentView!.bounds)
    screen.virtualMachine = guest
    screen.capturesSystemKeys = false
    window.contentView = screen
    window.contentAspectRatio = NSSize(width: 16, height: 10)
    window.center()
    guest.delegate = self
  }

  func applicationDidFinishLaunching(_ notification: Notification) {
    #if !GUEST_LAB_TEST
      window.makeKeyAndOrderFront(nil)
      window.makeFirstResponder(window.contentView)
      NSApp.activate()
    #endif
    guest.start { [self] result in
      switch result {
      case .failure(let error): finish(error)
      case .success:
        print("Setup guest started.")
        #if GUEST_LAB_TEST
          // Exercise the real event loop without opening the window or taking input.
          DispatchQueue.main.asyncAfter(deadline: .now() + 5) { [self] in
            guard guest.state == .running && !window.isVisible else {
              finish(Failure("Unexpected setup state."))
              return
            }
            forceStop()
          }
        #endif
      }
    }
  }

  private func forceStop() {
    guard guest.canStop else { return }
    forced = true
    guest.stop { [self] error in
      print("Setup stopped. Open setup and shut down normally before using this copy.")
      finish(error)
    }
  }

  func windowShouldClose(_ sender: NSWindow) -> Bool {
    if forced { return false }
    let alert = NSAlert()
    alert.messageText = "Shut down inside the guest"
    alert.informativeText =
      "Choose Shut Down from the guest’s Apple menu. If macOS is stuck, forcing a stop may lose unsaved work. The copy will be unavailable for trials until a normal shutdown."
    alert.addButton(withTitle: "Keep running")
    if guest.canStop { alert.addButton(withTitle: "Force stop") }
    alert.beginSheetModal(for: window) { [weak self] choice in
      if choice == .alertSecondButtonReturn { self?.forceStop() }
    }
    return false
  }

  func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
    _ = windowShouldClose(window)
    return .terminateCancel
  }

  func guestDidStop(_ virtualMachine: VZVirtualMachine) {
    clean = !forced
    finish(nil)
  }

  func virtualMachine(_ virtualMachine: VZVirtualMachine, didStopWithError error: Error) {
    finish(error)
  }

  private func finish(_ error: Error?) {
    failure = error
    NSApp.stop(nil)
    // Wake the native event loop even if no keyboard or mouse event arrives.
    if let event = NSEvent.otherEvent(
      with: .applicationDefined, location: .zero,
      modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil, subtype: 0, data1: 0, data2: 0
    ) {
      NSApp.postEvent(event, atStart: true)
    }
  }
}

/// Open the offline setup guest under root, optionally attaching read-only tools and an installer disk.
/// Returns after shutdown. Propagate startup, virtualization and file errors.
@MainActor
func openSetup(_ root: URL, tools: Bool = false, installer: URL? = nil) throws {
  let folder = root.appendingPathComponent("setup")
  let id = try validate(folder)
  try checkSpace(root, 24)
  let guest = try machine(folder, installing: false, identity: id, tools: tools, installer: installer)
  let marker = folder.appendingPathComponent(stopped)
  if files.fileExists(atPath: marker.path) { try files.removeItem(at: marker) }
  let app = NSApplication.shared
  #if GUEST_LAB_TEST
    app.setActivationPolicy(.prohibited)
  #else
    app.setActivationPolicy(.regular)
  #endif
  let session = SetupSession(guest: guest)
  app.delegate = session
  app.run()
  if let error = session.failure { throw error }
  guard guest.state == .stopped else { throw Failure("Setup did not stop cleanly.") }
  if session.clean && !session.forced {
    try id.dataRepresentation.write(to: marker, options: .withoutOverwriting)
    print("Setup guest shut down. Setup progress saved.")
  }
}
