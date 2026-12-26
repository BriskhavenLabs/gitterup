// Copy one operator-selected disk image into a read-only setup volume. Never
// mount or execute the supplied installer on the host.
import Darwin
import Foundation

/// Create a private temporary volume for the selected installer, run useDisk
/// with its URL and remove the volume on return. Throws on unsafe paths,
/// insufficient space, copying, packaging, guest or cleanup failures.
func withCompilerDisk(root: URL, installer: URL, useDisk: (URL) throws -> Void) throws {
  let previous = try files.contentsOfDirectory(atPath: root.path).contains {
    $0.hasPrefix("compiler-") && UUID(uuidString: String($0.dropFirst(9))) != nil
  }
  guard !previous else {
    throw Failure("Inspect the earlier compiler disk folder before starting another setup.")
  }
  let input = open(installer.path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
  guard input >= 0 else { throw Failure("Choose a readable local installer without links.") }
  let source = FileHandle(fileDescriptor: input, closeOnDealloc: true)
  defer { try? source.close() }
  var info = stat()
  guard installer.pathExtension.lowercased() == "dmg",
    fstat(input, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_nlink == 1,
    info.st_uid == getuid(), info.st_mode & 0o022 == 0,
    info.st_size >= 512, info.st_size < 4_294_967_296
  else { throw Failure("Select a private Command Line Tools disk image under 4 GiB.") }
  // This file-format check prevents mistakes. It cannot authenticate a publisher.
  try source.seek(toOffset: UInt64(info.st_size - 512))
  guard try source.read(upToCount: 4) == Data("koly".utf8) else {
    throw Failure("Expected a complete Apple disk image.")
  }
  try source.seek(toOffset: 0)
  try checkSpace(root, 26 + 2 * UInt64(info.st_size / (1 << 30)))
  let folder = root.appendingPathComponent("compiler-" + UUID().uuidString)
  try newFolder(folder)
  do {
    let stage = folder.appendingPathComponent("input")
    try newFolder(stage)
    let copy = stage.appendingPathComponent("Command Line Tools.dmg")
    let output = open(copy.path, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0o600)
    guard output >= 0 else { throw Failure("Unable to stage the installer.") }
    let sink = FileHandle(fileDescriptor: output, closeOnDealloc: true)
    do {
      defer { try? sink.close() }
      var left = Int(info.st_size)
      while left > 0 {
        guard let chunk = try source.read(upToCount: min(left, 1024 * 1024)), !chunk.isEmpty else {
          throw Failure("The selected disk image changed during setup.")
        }
        try sink.write(contentsOf: chunk)
        left -= chunk.count
      }
      try sink.synchronize()
    }
    var after = stat()
    guard fstat(input, &after) == 0, after.st_size == info.st_size,
      after.st_ctimespec.tv_sec == info.st_ctimespec.tv_sec,
      after.st_ctimespec.tv_nsec == info.st_ctimespec.tv_nsec
    else { throw Failure("The selected disk image changed during setup.") }
    let disk = folder.appendingPathComponent("installer.iso")
    let task = Process()
    task.executableURL = URL(fileURLWithPath: "/usr/bin/hdiutil")
    task.arguments = ["makehybrid", "-quiet", "-iso", "-hfs", "-default-volume-name",
                      "DeveloperTools", "-o", disk.path, stage.path]
    try task.run()
    task.waitUntilExit()
    guard task.terminationReason == .exit && task.terminationStatus == 0,
      chmod(disk.path, 0o400) == 0
    else { throw Failure("Could not create the read-only installer disk.") }
    try files.removeItem(at: copy)
    try useDisk(disk)
  } catch {
    try files.removeItem(at: folder)
    throw error
  }
  try files.removeItem(at: folder)
}
