// Only compiled in the isolated test helper. Never open a virtual machine here.
import Darwin
import Foundation

/// Check framing with local socket pairs and no guest. Returns on success.
/// Throws if data is accepted early, a wrong status succeeds or local I/O fails.
func testWorkspaceReplies() throws {
  for (message, expected, requireBuild) in [
    ("okay", "", false), ("none", "", false), ("made", "", false), ("made", "", true),
    ("user", "standard user", true), ("disk", "temporary workspace", true),
    ("okay", "Command Line Tools", true), ("none", "Command Line Tools", true),
    ("fail", "compile or run", true), ("fail", "compile or run", false),
    ("ok", "Invalid", false), ("", "Invalid", true), ("made!", "Invalid", true), ("nope", "Invalid", true),
  ] {
    var pair = [Int32](repeating: -1, count: 2)
    guard socketpair(AF_UNIX, SOCK_STREAM, 0, &pair) == 0 else {
      throw Failure("Cannot create a local test socket.")
    }
    defer {
      close(pair[0])
      close(pair[1])
    }
    var reply = WorkspaceReply()
    reply.requireBuild = requireBuild
    var accepted = false
    do {
      if try reply.poll(pair[0]) { throw Failure("Accepted an empty socket.") }
      for var byte in message.utf8 {
        guard write(pair[1], &byte, 1) == 1 else { throw Failure("Could not write test byte.") }
        if try reply.poll(pair[0]) { throw Failure("Accepted an unfinished message.") }
      }
      shutdown(pair[1], SHUT_WR)
      accepted = try reply.poll(pair[0])
    } catch {
      guard !expected.isEmpty && error.localizedDescription.contains(expected) else { throw error }
      continue
    }
    guard accepted && expected.isEmpty else { throw Failure("Incorrect reply handling.") }
  }
  print("Fragmented replies, workspace errors and invalid messages passed.")
}
