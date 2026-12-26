// A private receipt identifies each completed clone before virtualization
// starts. Never infer ownership from a folder name alone.
import Darwin
import Foundation

private struct FileID: Codable, Equatable {
  let device: Int32
  let inode: UInt64
  let created: Int
  let nanoseconds: Int

  init(_ url: URL, directory: Bool = false) throws {
    var info = stat()
    guard lstat(url.path, &info) == 0,
      info.st_uid == getuid(),
      info.st_mode & 0o077 == 0,
      info.st_mode & S_IFMT == (directory ? S_IFDIR : S_IFREG),
      directory || info.st_nlink == 1
    else { throw Failure("A lab file changed or is linked. Inspect the lab before retrying.") }
    device = info.st_dev
    inode = info.st_ino
    created = info.st_birthtimespec.tv_sec
    nanoseconds = info.st_birthtimespec.tv_nsec
  }
}

private struct Receipt: Codable {
  let root: FileID
  let name: String
  let directory: FileID
  let copies: [String: FileID]
}

private let record = ".guest-lab-trial.json"

/// Record an empty guest directory or add one newly cloned file by name.
/// Return nothing. Fail if an existing receipt, directory or copy was replaced.
func rememberTrial(root: URL, folder: URL, adding: String? = nil) throws {
  let url = root.appendingPathComponent(record)
  let directory = try FileID(folder, directory: true)
  let owner = try FileID(root, directory: true)
  var copies = [String: FileID]()
  if let part = adding {
    _ = try FileID(url)
    let previous = try JSONDecoder().decode(Receipt.self, from: Data(contentsOf: url))
    guard previous.root == owner, previous.directory == directory,
      previous.name == folder.lastPathComponent, parts.contains(part),
      previous.copies[part] == nil
    else { throw Failure("The in-progress trial record changed.") }
    copies = previous.copies
    for (name, identity) in copies {
      guard parts.contains(name), try FileID(folder.appendingPathComponent(name)) == identity
      else { throw Failure("A previous guest copy changed.") }
    }
    copies[part] = try FileID(folder.appendingPathComponent(part))
  }
  let receipt = Receipt(
    root: owner, name: folder.lastPathComponent, directory: directory, copies: copies)
  try JSONEncoder().encode(receipt).write(
    to: url, options: adding == nil ? .withoutOverwriting : .atomic)
  let file = try FileHandle(forWritingTo: url)
  try file.synchronize()
  try file.close()
}

// A dead helper releases the lab lock. Its virtualization service may still
// have the guest disk open. Refuse recovery until those handles disappear.
private func requireClosed(_ url: URL) throws {
  var pid: pid_t = 0
  let count = proc_listpidspath(
    UInt32(PROC_ALL_PIDS), 0, url.path, 0, &pid, Int32(MemoryLayout<pid_t>.size))
  guard count == 0 else {
    throw Failure("Cannot confirm the guest files are idle. Wait for shutdown and retry recovery.")
  }
}

/// With the exclusive lab lock held, remove only recorded disposable files.
/// Returns true if a receipt was cleared. Unknown contents or changed identities
/// stop cleanup. Recovery additionally checks for open file references.
@discardableResult
func removeTrial(root: URL, recovering: Bool) throws -> Bool {
  let url = root.appendingPathComponent(record)
  let names = try files.contentsOfDirectory(atPath: root.path)
  guard names.contains(record) else { return false }
  let receiptID = try FileID(url)
  let receipt = try JSONDecoder().decode(Receipt.self, from: Data(contentsOf: url))
  guard try FileID(root, directory: true) == receipt.root,
    let id = UUID(uuidString: String(receipt.name.dropFirst(6))),
    receipt.name == "trial-" + id.uuidString,
    Set(receipt.copies.keys).isSubset(of: Set(parts))
  else { throw Failure("The trial record does not belong to this lab.") }
  let folder = root.appendingPathComponent(receipt.name)
  if names.contains(receipt.name) {
    guard try FileID(folder, directory: true) == receipt.directory else {
      throw Failure("The trial directory changed. Inspect the lab before retrying.")
    }
    let entries = try files.contentsOfDirectory(atPath: folder.path)
    guard Set(entries).isSubset(of: Set(receipt.copies.keys)) else {
      throw Failure("The trial contains unexpected files. Nothing was removed.")
    }
    for name in entries {
      let file = folder.appendingPathComponent(name)
      guard try FileID(file) == receipt.copies[name] else {
        throw Failure("A disposable file was replaced. Nothing was removed.")
      }
      if recovering { try requireClosed(file) }
    }
    for name in entries {
      let file = folder.appendingPathComponent(name)
      guard try FileID(folder, directory: true) == receipt.directory,
        try FileID(file) == receipt.copies[name], unlink(file.path) == 0
      else { throw Failure("Could not remove the disposable files. Retry recovery.") }
    }
    guard try FileID(folder, directory: true) == receipt.directory, rmdir(folder.path) == 0 else {
      throw Failure("Could not remove the trial directory. Retry recovery.")
    }
  }
  guard try FileID(url) == receiptID, unlink(url.path) == 0 else {
    throw Failure("Could not clear the trial record. Retry recovery.")
  }
  return true
}
