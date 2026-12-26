// Apple Silicon guest lifecycle experiment. Keep the source image offline and
// unmodified. No host shares, network devices, signing keys or project code.
import Darwin
import Foundation
import Virtualization

let files = FileManager.default
private let gib: UInt64 = 1 << 30

struct Failure: LocalizedError {
  let message: String
  init(_ message: String) { self.message = message }
  var errorDescription: String? { message }
}

/// Create an owner-only directory at url. Fail if it already exists or creation fails.
func newFolder(_ url: URL) throws {
  guard mkdir(url.path, 0o700) == 0 else {
    throw Failure("Cannot create a new folder. Check permissions and existing lab files.")
  }
}

/// Check free space in folder against minimum GiB. Throw on a shortfall or failed lookup.
func checkSpace(_ folder: URL, _ minimum: UInt64) throws {
  let attributes = try files.attributesOfFileSystem(forPath: folder.path)
  guard let free = attributes[.systemFreeSize] as? NSNumber, free.uint64Value >= minimum * gib
  else {
    throw Failure("The lab needs at least \(minimum) GiB free on its drive.")
  }
}

private struct Hardware: Codable {
  let model: Data
  let cpu: Int
  let memory: UInt64
  let build: String
}

/// Build and return an offline guest from folder using the given identity.
/// Optionally attach the setup disk or the workspace socket. Create boot storage when installing. Throw on invalid files or hardware.
@MainActor
func machine(
  _ folder: URL, installing: Bool, identity: VZMacMachineIdentifier = VZMacMachineIdentifier(),
  tools: Bool = false, installer: URL? = nil, verify: Bool = false
) throws -> VZVirtualMachine {
  let hardware = try JSONDecoder().decode(
    Hardware.self, from: Data(contentsOf: folder.appendingPathComponent("hardware.json")))
  guard let model = VZMacHardwareModel(dataRepresentation: hardware.model), model.isSupported else {
    throw Failure("This Mac cannot use the saved guest hardware model.")
  }
  let platform = VZMacPlatformConfiguration()
  platform.hardwareModel = model
  platform.machineIdentifier = identity
  let aux = folder.appendingPathComponent("auxiliary")
  if installing {
    platform.auxiliaryStorage = try VZMacAuxiliaryStorage(
      creatingStorageAt: aux, hardwareModel: model, options: [])
  } else {
    guard files.isReadableFile(atPath: aux.path) else {
      throw Failure("Cannot load the guest boot data.")
    }
    platform.auxiliaryStorage = VZMacAuxiliaryStorage(contentsOf: aux)
  }
  let config = VZVirtualMachineConfiguration()
  config.platform = platform
  config.bootLoader = VZMacOSBootLoader()
  config.cpuCount = hardware.cpu
  config.memorySize = hardware.memory
  let disk = try VZDiskImageStorageDeviceAttachment(
    url: folder.appendingPathComponent("disk.img"), readOnly: false)
  config.storageDevices = [VZVirtioBlockDeviceConfiguration(attachment: disk)]
  if tools {
    let media = URL(fileURLWithPath: CommandLine.arguments[0]).resolvingSymlinksInPath()
      .deletingLastPathComponent().appendingPathComponent("guest-tools.iso")
    var info = stat()
    guard lstat(media.path, &info) == 0, info.st_mode & S_IFMT == S_IFREG,
      info.st_uid == getuid(), info.st_mode & 0o022 == 0, info.st_nlink == 1
    else { throw Failure("Build the guest tools disk with macos/media.sh first.") }
    let attachment = try VZDiskImageStorageDeviceAttachment(url: media, readOnly: true)
    config.storageDevices.append(VZUSBMassStorageDeviceConfiguration(attachment: attachment))
  }
  if let installer {
    guard tools && !installing && !verify else { throw Failure("Installer requires setup mode.") }
    let disk = try VZDiskImageStorageDeviceAttachment(url: installer, readOnly: true)
    config.storageDevices.append(VZUSBMassStorageDeviceConfiguration(attachment: disk))
  }
  if verify { config.socketDevices = [VZVirtioSocketDeviceConfiguration()] }
  let display = VZMacGraphicsDeviceConfiguration()
  display.displays = [
    VZMacGraphicsDisplayConfiguration(widthInPixels: 1440, heightInPixels: 900, pixelsPerInch: 110)
  ]
  config.graphicsDevices = [display]
  config.keyboards = [VZUSBKeyboardConfiguration()]
  config.pointingDevices = [VZUSBScreenCoordinatePointingDeviceConfiguration()]
  config.entropyDevices = [VZVirtioEntropyDeviceConfiguration()]
  try config.validate()
  return VZVirtualMachine(configuration: config)
}

@MainActor
private func install(_ root: URL) async throws {
  try checkSpace(root, 96)
  let media = root.appendingPathComponent("restore.ipsw")
  let info = try media.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey])
  guard info.isRegularFile == true, info.isSymbolicLink != true else {
    throw Failure("Use a local restore image from Apple.")
  }
  let image: VZMacOSRestoreImage = try await withCheckedThrowingContinuation { continuation in
    VZMacOSRestoreImage.load(from: media) { continuation.resume(with: $0) }
  }
  guard image.isSupported, let requirements = image.mostFeaturefulSupportedConfiguration else {
    throw Failure("This restore image is incompatible with the Mac.")
  }
  let hardware = Hardware(
    model: requirements.hardwareModel.dataRepresentation,
    cpu: max(4, requirements.minimumSupportedCPUCount),
    memory: max(8 * gib, requirements.minimumSupportedMemorySize),
    build: image.buildVersion)
  let base = root.appendingPathComponent("base")
  guard !files.fileExists(atPath: base.path) else { throw Failure("The base already exists.") }
  let staging = root.appendingPathComponent("installing")
  try newFolder(staging)
  try JSONEncoder().encode(hardware).write(to: staging.appendingPathComponent("hardware.json"))
  let disk = staging.appendingPathComponent("disk.img")
  guard files.createFile(atPath: disk.path, contents: nil) else {
    throw Failure("Cannot create the guest disk.")
  }
  let handle = try FileHandle(forWritingTo: disk)
  try handle.truncate(atOffset: 80 * gib)
  try handle.close()
  let guest = try machine(staging, installing: true)
  let installer = VZMacOSInstaller(virtualMachine: guest, restoringFromImageAt: media)
  print("Installing macOS build \(hardware.build) on the new guest disk.")
  let observer = installer.progress.observe(\.fractionCompleted, options: [.new]) { value, _ in
    print("Installation \(Int(value.fractionCompleted * 100))%")
  }
  defer { observer.invalidate() }
  try await installer.install()
  // Completing the restore and stopping the VM are separate events.
  // Allow a normal shutdown first, then stop the lab VM if it remains active.
  if guest.canRequestStop { try guest.requestStop() }
  for _ in 0..<30 where guest.state != .stopped && guest.state != .error {
    try await Task.sleep(for: .seconds(1))
  }
  if guest.canStop {
    print("Stopping the restored guest.")
    try await guest.stop()
  }
  guard guest.state == .stopped else {
    throw Failure("Cannot verify shutdown of the restored guest. The base was not published.")
  }
  // An accidental write should fail even if a later change opens the original.
  for name in parts {
    try files.setAttributes(
      [.posixPermissions: 0o400], ofItemAtPath: staging.appendingPathComponent(name).path)
  }
  try files.moveItem(at: staging, to: base)
  print("Base installed. No guest account has been created.")
}

let parts = ["hardware.json", "auxiliary", "disk.img"]

/// Clone the named guest file from base into folder and make it private.
/// Return nothing. Reject links and fail if an exclusive clone is unavailable.
func clonePart(_ name: String, from base: URL, into folder: URL) throws {
  guard try base.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink != true else {
    throw Failure("The base folder must not be a symbolic link.")
  }
  let source = base.appendingPathComponent(name)
  let info = try source.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey])
  guard info.isRegularFile == true, info.isSymbolicLink != true,
    clonefile(source.path, folder.appendingPathComponent(name).path, UInt32(CLONE_NOFOLLOW))
      == 0
  else {
    throw Failure("Cannot clone the guest. Use a complete local base on an APFS drive.")
  }
  try files.setAttributes(
    [.posixPermissions: 0o600], ofItemAtPath: folder.appendingPathComponent(name).path)
}

private func disposableCopy(_ root: URL, base: URL) throws -> URL {
  let folder = root.appendingPathComponent("trial-" + UUID().uuidString)
  try newFolder(folder)
  try rememberTrial(root: root, folder: folder)
  do {
    for name in parts {
      try clonePart(name, from: base, into: folder)
      try rememberTrial(root: root, folder: folder, adding: name)
    }
    return folder
  } catch {
    try removeTrial(root: root, recovering: false)
    throw error
  }
}

private func unfinished(_ root: URL) throws -> [String] {
  try files.contentsOfDirectory(atPath: root.path).filter {
    $0.hasPrefix("trial-") && UUID(uuidString: String($0.dropFirst(6))) != nil
  }
}

@MainActor
private func trial(_ root: URL, prepared: Bool = false, verify: Bool = false, requireBuild: Bool = false) async throws {
  try checkSpace(root, 24)
  let source = try prepared ? preparedSource(root) : root.appendingPathComponent("base")
  let folder = try disposableCopy(root, base: source)
  let guest: VZVirtualMachine
  do {
    guest = try machine(folder, installing: false, verify: verify)
    try await guest.start()
  } catch {
    try removeTrial(root: root, recovering: false)
    throw error
  }
  print("The isolated guest started. Checking for an early exit.")
  do {
    if verify {
      try await verifyWorkspace(guest, requireBuild: requireBuild)
    } else {
      try await Task.sleep(for: .seconds(45))
    }
    guard guest.state == .running else { throw Failure("Guest stopped during the trial.") }
    try await guest.stop()
    guard guest.state == .stopped else { throw Failure("Guest did not stop.") }
  } catch {
    if guest.canStop { try await guest.stop() }
    if guest.state == .stopped || guest.state == .error {
      try removeTrial(root: root, recovering: false)
    }
    throw error
  }
  try removeTrial(root: root, recovering: false)
  guard try unfinished(root).isEmpty else { throw Failure("Check the lab for a remaining trial.") }
  if verify {
    if requireBuild {
      print("Guest reported a successful native sample build and execution. Disposable copy removed.")
      return
    }
    print("Guest reported a standard account and working temporary storage. Disposable copy removed.")
    return
  }
  print(
    "Guest ran for 45 seconds, stopped and was removed. Guest login and build readiness remain untested."
  )
}

private func download(_ root: URL) async throws {
  try checkSpace(root, 128)
  let media = root.appendingPathComponent("restore.ipsw")
  guard !files.fileExists(atPath: media.path) else {
    throw Failure("Restore image already exists.")
  }
  let image = try await VZMacOSRestoreImage.latestSupported
  guard image.isSupported, image.url.scheme == "https" else {
    throw Failure("No supported restore image available.")
  }
  print("Downloading Apple restore build \(image.buildVersion).")
  let (temporary, response) = try await URLSession.shared.download(from: image.url)
  guard let http = response as? HTTPURLResponse, http.statusCode == 200, http.url?.scheme == "https"
  else {
    throw Failure("Apple restore download failed.")
  }
  try files.moveItem(at: temporary, to: media)
  print("Restore image downloaded.")
}

@main
private struct GuestLab {
  @MainActor
  static func main() async {
    umask(0o077)
    setbuf(stdout, nil)
    do {
      let args = CommandLine.arguments
      #if GUEST_LAB_TEST
        if args.count == 2 && args[1] == "test-replies" {
          try testWorkspaceReplies()
          return
        }
      #endif
      let compiler = args.count > 1 && args[1] == "setup-compiler"
      guard args.count == (compiler ? 4 : 3) else {
        throw Failure(
          "Use guest-lab probe, download, install, prepare, setup, setup-tools, trial-prepared, verify, verify-build, recover or trial followed by the lab directory. For setup-compiler add the installer path after the directory."
        )
      }
      guard VZVirtualMachine.isSupported else { throw Failure("Virtualization is unavailable.") }
      let root = URL(fileURLWithPath: args[2], isDirectory: true)
      let lock = open(root.path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW)
      guard lock >= 0, flock(lock, LOCK_EX | LOCK_NB) == 0 else {
        throw Failure("Create a private lab directory first and run one operation at a time.")
      }
      defer { close(lock) }
      var info = stat()
      guard fstat(lock, &info) == 0, info.st_uid == getuid(), info.st_mode & 0o077 == 0 else {
        throw Failure("Use a private folder owned by your account with permissions 700.")
      }
      guard !files.fileExists(atPath: root.appendingPathComponent("installing").path) else {
        throw Failure(
          "A previous installation is unfinished. Inspect the staging folder before trying again.")
      }
      if ["trial", "trial-prepared", "verify", "verify-build", "recover"].contains(args[1]) {
        if try removeTrial(root: root, recovering: true) {
          print("Recovered an interrupted disposable guest.")
        }
      }
      guard try unfinished(root).isEmpty else {
        throw Failure("An earlier trial is still present. Inspect it before running the lab again.")
      }
      switch args[1] {
      case "prepare": try prepareSetup(root)
      case "setup": try openSetup(root)
      case "setup-compiler":
        try withCompilerDisk(root: root, installer: URL(fileURLWithPath: args[3])) { disk in
          #if GUEST_LAB_TEST
            // Inspect the outer volume after shutdown without mounting a guest disk.
            try files.copyItem(at: disk, to: root.appendingPathComponent("test-volume.iso"))
          #endif
          try openSetup(root, tools: true, installer: disk)
        }
      case "setup-tools": try openSetup(root, tools: true)
      case "verify": try await trial(root, prepared: true, verify: true)
      case "verify-build": try await trial(root, prepared: true, verify: true, requireBuild: true)
      case "trial-prepared": try await trial(root, prepared: true)
      case "recover": print("No remaining trial guests.")
      case "trial": try await trial(root)
      case "download": try await download(root)
      case "probe":
        let image = try await VZMacOSRestoreImage.latestSupported
        print("Apple restore build \(image.buildVersion) · supported \(image.isSupported)")
        try checkSpace(root, 128)
      case "install": try await install(root)
      default: throw Failure("Unknown lab operation.")
      }
    } catch {
      FileHandle.standardError.write(Data("Guest lab failed. \(error.localizedDescription)\n".utf8))
      exit(1)
    }
  }
}
