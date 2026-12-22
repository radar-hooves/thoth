// Thoth Live Words: a palette input method that shows Thoth's provisional words
// as marked text at the text cursor of the frontmost app, and replaces them with
// the final text. It never touches keys and never changes the keyboard layout.
//
// Thoth serves a Unix socket; this process is its client. Newline-delimited JSON.
//   Thoth -> here: {"mark":"text"} {"commit":"text","id":n} {"clear":true}
//   here -> Thoth: {"active":"<client bundle id>"} {"inactive":true}
//                  {"committed":true|false,"id":n}
// While secure event input is on (password fields, the lock screen) nothing is
// marked and every commit is refused, checked at each mark and commit.

import Carbon.HIToolbox
import Cocoa
import CommonCrypto
import InputMethodKit
import Security

private func fail(_ message: String) -> Never {
  NSLog("ThothLive: %@", message)
  exit(1)
}

private let info = Bundle.main.infoDictionary ?? [:]
private let socketPath: String = {
  guard let relative = info["ThothLiveSocket"] as? String else { fail("ThothLiveSocket missing") }
  return NSHomeDirectory() + "/" + relative
}()
private let serverIdentifier: String = {
  guard let id = info["ThothLiveServerIdentifier"] as? String else {
    fail("ThothLiveServerIdentifier missing")
  }
  return id
}()

private let noRange = NSRange(location: NSNotFound, length: NSNotFound)

// MARK: Peer verification

/// The leaf certificate's SHA-1 in the form codesign's `H"..."` takes, or nil
/// when this process is ad-hoc signed.
private func ownLeafHash() -> String? {
  var me: SecCode?
  var code: SecStaticCode?
  var signing: CFDictionary?
  guard SecCodeCopySelf([], &me) == errSecSuccess, let me,
    SecCodeCopyStaticCode(me, [], &code) == errSecSuccess, let code,
    SecCodeCopySigningInformation(code, SecCSFlags(rawValue: kSecCSSigningInformation), &signing)
      == errSecSuccess,
    let dict = signing as? [String: Any],
    let certificates = dict[kSecCodeInfoCertificates as String] as? [SecCertificate],
    let leaf = certificates.first
  else { return nil }
  let der = SecCertificateCopyData(leaf) as Data
  var digest = [UInt8](repeating: 0, count: Int(CC_SHA1_DIGEST_LENGTH))
  der.withUnsafeBytes { _ = CC_SHA1($0.baseAddress, CC_LONG(der.count), &digest) }
  return digest.map { String(format: "%02x", $0) }.joined()
}

/// The server must be the app this input method ships inside: its identifier,
/// and when this process is signed with a certificate, that same leaf. Release
/// builds pin the certificate leaf; an ad-hoc (source) build trusts any process
/// signed with the identifier.
private let serverRequirement: SecRequirement? = {
  var text = "identifier \"\(serverIdentifier)\""
  if let leaf = ownLeafHash() { text += " and certificate leaf = H\"\(leaf)\"" }
  var requirement: SecRequirement?
  guard SecRequirementCreateWithString(text as CFString, [], &requirement) == errSecSuccess
  else { return nil }
  return requirement
}()

private func peerIsThoth(_ fd: Int32) -> Bool {
  guard let requirement = serverRequirement else { return false }
  var token = audit_token_t()
  var length = socklen_t(MemoryLayout<audit_token_t>.size)
  guard getsockopt(fd, SOL_LOCAL, LOCAL_PEERTOKEN, &token, &length) == 0 else { return false }
  let attributes =
    [kSecGuestAttributeAudit: Data(bytes: &token, count: MemoryLayout<audit_token_t>.size)]
    as CFDictionary
  var guest: SecCode?
  guard SecCodeCopyGuestWithAttributes(nil, attributes, [], &guest) == errSecSuccess, let guest
  else { return false }
  return SecCodeCheckValidity(guest, [], requirement) == errSecSuccess
}

// MARK: State (main thread only, except the connection)

private typealias Client = IMKTextInput & NSObjectProtocol

private var activeClient: (any Client)?
private var liveText = ""
/// The clients that hold our marked text. An empty marked text sent to a client
/// without any would replace its selection, so only these ever get one.
private var markedClients: [any Client] = []

private func holdsMarks(_ target: any Client) -> Bool {
  markedClients.contains { $0 === target }
}

private func showMarked() {
  if IsSecureEventInputEnabled() {
    clearAllMarked()
    return
  }
  guard let activeClient, !liveText.isEmpty else { return }
  // Styled as Apple Dictation draws its words: underlined, no background. A plain
  // string leaves the style to the client, and Chromium-based apps highlight it.
  let marked = NSAttributedString(
    string: liveText, attributes: [.underlineStyle: NSUnderlineStyle.single.rawValue])
  activeClient.setMarkedText(
    marked, selectionRange: NSRange(location: (liveText as NSString).length, length: 0),
    replacementRange: noRange)
  if !holdsMarks(activeClient) { markedClients.append(activeClient) }
}

private func clearMarked(in target: (any Client)?) {
  guard let target, holdsMarks(target) else { return }
  target.setMarkedText(
    "", selectionRange: NSRange(location: 0, length: 0), replacementRange: noRange)
  markedClients.removeAll { $0 === target }
}

private func clearAllMarked() {
  for target in markedClients { clearMarked(in: target) }
}

private func reportClient() {
  if let id = activeClient?.bundleIdentifier() {
    send(["active": id])
  } else {
    send(["inactive": true])
  }
}

private func handle(_ message: [String: Any]) {
  if let text = message["mark"] as? String {
    liveText = text
    if text.isEmpty { clearAllMarked() } else { showMarked() }
  } else if let text = message["commit"] as? String {
    let id = message["id"] ?? NSNull()
    if IsSecureEventInputEnabled() {
      clearAllMarked()
      send(["committed": false, "id": id])
    } else if let activeClient {
      for other in markedClients where other !== activeClient { clearMarked(in: other) }
      activeClient.insertText(text, replacementRange: noRange)
      markedClients.removeAll()
      liveText = ""
      send(["committed": true, "id": id])
    } else {
      send(["committed": false, "id": id])
    }
  } else if message["clear"] != nil {
    liveText = ""
    clearAllMarked()
  }
}

// MARK: Connection

private let writeLock = NSLock()
private var connection: Int32 = -1

private func send(_ message: [String: Any]) {
  guard var data = try? JSONSerialization.data(withJSONObject: message) else { return }
  data.append(0x0A)
  writeLock.lock()
  defer { writeLock.unlock() }
  guard connection >= 0 else { return }
  let sent = data.withUnsafeBytes { write(connection, $0.baseAddress, data.count) }
  if sent != data.count { shutdown(connection, SHUT_RDWR) }
}

private func openSocket() -> Int32? {
  let fd = socket(AF_UNIX, SOCK_STREAM, 0)
  guard fd >= 0 else { return nil }
  var on: Int32 = 1
  setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
  var address = sockaddr_un()
  address.sun_family = sa_family_t(AF_UNIX)
  let capacity = MemoryLayout.size(ofValue: address.sun_path)
  guard socketPath.utf8.count < capacity else { close(fd); return nil }
  withUnsafeMutablePointer(to: &address.sun_path) {
    $0.withMemoryRebound(to: CChar.self, capacity: capacity) { _ = strlcpy($0, socketPath, capacity) }
  }
  let connected = withUnsafePointer(to: &address) {
    $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
      connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
    }
  }
  guard connected == 0, peerIsThoth(fd) else { close(fd); return nil }
  return fd
}

private func readLoop(_ fd: Int32) {
  var pending = Data()
  var chunk = [UInt8](repeating: 0, count: 4096)
  while true {
    let count = read(fd, &chunk, chunk.count)
    if count <= 0 { return }
    pending.append(contentsOf: chunk[0..<count])
    while let newline = pending.firstIndex(of: 0x0A) {
      let line = pending[pending.startIndex..<newline]
      pending.removeSubrange(pending.startIndex...newline)
      guard let message = try? JSONSerialization.jsonObject(with: line) as? [String: Any]
      else { continue }
      DispatchQueue.main.async { handle(message) }
    }
  }
}

private func connectForever() {
  var backoff = 0.25
  while true {
    if let fd = openSocket() {
      backoff = 0.25
      writeLock.lock()
      connection = fd
      writeLock.unlock()
      DispatchQueue.main.async { reportClient() }
      readLoop(fd)
      writeLock.lock()
      connection = -1
      writeLock.unlock()
      close(fd)
      DispatchQueue.main.async {
        liveText = ""
        clearAllMarked()
      }
    }
    Thread.sleep(forTimeInterval: backoff)
    backoff = min(backoff * 2, 2.0)
  }
}

// MARK: Input controller

@objc(ThothLiveController)
class ThothLiveController: IMKInputController {
  override func activateServer(_ sender: Any!) {
    super.activateServer(sender)
    activeClient = sender as? (any Client)
    reportClient()
    showMarked()
  }

  override func deactivateServer(_ sender: Any!) {
    let leaving = sender as? (any Client)
    clearMarked(in: leaving)
    if let leaving, let current = activeClient, leaving === current {
      activeClient = nil
      reportClient()
    }
    super.deactivateServer(sender)
  }

  override func recognizedEvents(_ sender: Any!) -> Int {
    Int(NSEvent.EventTypeMask.keyDown.rawValue)
  }

  // Every key passes through; provisional words are cleared first so a
  // keystroke can never commit them.
  override func handle(_ event: NSEvent!, client sender: Any!) -> Bool {
    clearMarked(in: sender as? (any Client))
    return false
  }
}

let connectionName = info["InputMethodConnectionName"] as? String ?? ""
private let server = IMKServer(name: connectionName, bundleIdentifier: Bundle.main.bundleIdentifier)
Thread.detachNewThread(connectForever)
NSApplication.shared.run()
