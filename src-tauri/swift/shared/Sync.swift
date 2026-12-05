import CloudKit
import Foundation
import ObjectiveC
import Security

#if os(iOS)
import UIKit
#else
import AppKit
#endif

// Nura's only CloudKit code. It runs CKSyncEngine on the private database and moves sealed bytes between
// CloudKit and the sync folder. Rust (src-tauri/src/sync/) seals, opens, merges and keeps every record's
// state. Swift never reads what a record holds, and its callbacks into Rust only write a file and return.
//
// CloudKit sees one record type with one Bytes field, under names that are HMACs. The engine's own state
// (change tokens) and each record's system fields live in the sync folder, which holds no plaintext.

private let containerID = "iCloud.com.chasebank87.nura"
private let recordType = "R"
private let bytesKey = "b"
// A piece of a document file in the blob zone: the bytes as an asset, and one small field that a fetch
// without assets can ask for.
private let pieceType = "C"
private let assetKey = "a"
private let markKey = "m"

// Events for Rust. These match `event` in src-tauri/src/sync/worker.rs.
private let eventFetched: Int32 = 1
private let eventSent: Int32 = 2
private let eventError: Int32 = 3
private let eventAccount: Int32 = 4
private let eventReset: Int32 = 5
private let eventZoneGone: Int32 = 6
private let eventReceived: Int32 = 7
private let zoneDeleted: Int32 = 0
private let zonePurged: Int32 = 1
private let zoneReset: Int32 = 2
private let zoneBlobDeleted: Int32 = 3

// Notes about one document file piece. These match `note` in src-tauri/src/sync/blobs.rs.
private let pieceSeen: Int32 = 1
private let pieceGone: Int32 = 2
private let pieceSent: Int32 = 3
private let pieceGot: Int32 = 4
private let pieceDeleted: Int32 = 5

public typealias SyncFetched = @convention(c) (UnsafePointer<CChar>, UnsafePointer<UInt8>?, Int) -> Bool
public typealias SyncSent = @convention(c) (UnsafePointer<CChar>, UnsafePointer<UInt8>?, Int) -> Void
public typealias SyncConflict = @convention(c) (UnsafePointer<CChar>) -> Void
public typealias SyncEvent = @convention(c) (Int32, Int32) -> Void
public typealias SyncFits = @convention(c) (Int, Int, Int) -> Bool
public typealias SyncBlob = @convention(c) (Int32, UnsafePointer<CChar>, UnsafePointer<CChar>?) -> Bool

/// A record or zone name: 64 lowercase hex digits. Nothing else becomes a file name.
private func validName(_ name: String) -> Bool {
    name.utf8.count == 64 && name.utf8.allSatisfy { ($0 >= 48 && $0 <= 57) || ($0 >= 97 && $0 <= 102) }
}

private func code(_ error: Error) -> Int32 {
    (error as? CKError).map { Int32($0.code.rawValue) } ?? -1
}

/// What one transport may still do to Rust and the sync folder. A key reset closes it (`ns_sync_halt`)
/// before Rust replaces the folder, so a transport on the old zones never writes into the new folder or
/// reports to Rust after that: no old change token, engine state or "zone deleted" from it lands there.
/// Closing waits for a callback or write in progress, which only touches files and never the vault.
private final class Gate: @unchecked Sendable {
    private let lock = NSLock()
    private var open = true

    /// Runs `body` while the gate is open, or gives `closed`.
    func pass<T>(_ closed: T, _ body: () -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return open ? body() : closed
    }

    func close() {
        lock.withLock { open = false }
    }
}

private struct Callbacks {
    let fetchedCall: SyncFetched
    let sentCall: SyncSent
    let conflictCall: SyncConflict
    let eventCall: SyncEvent
    let fits: SyncFits
    let blobCall: SyncBlob
    let gate: Gate

    /// Writes to the sync folder that Swift makes itself: tokens, engine state and system fields.
    func write(_ body: () -> Void) {
        gate.pass((), body)
    }

    func event(_ kind: Int32, _ code: Int32) {
        gate.pass(()) { eventCall(kind, code) }
    }

    func conflict(_ name: UnsafePointer<CChar>) {
        gate.pass(()) { conflictCall(name) }
    }

    func piece(_ kind: Int32, _ name: String, _ file: URL? = nil) -> Bool {
        gate.pass(false) {
            name.withCString { name in
                guard let file else { return blobCall(kind, name, nil) }
                return file.path.withCString { blobCall(kind, name, $0) }
            }
        }
    }

    func deliver(_ name: String, _ data: Data) -> Bool {
        gate.pass(false) {
            data.withUnsafeBytes { raw in
                name.withCString { fetchedCall($0, raw.bindMemory(to: UInt8.self).baseAddress, raw.count) }
            }
        }
    }

    func saved(_ name: String, _ data: Data) {
        gate.pass(()) {
            data.withUnsafeBytes { raw in
                name.withCString { sentCall($0, raw.bindMemory(to: UInt8.self).baseAddress, raw.count) }
            }
        }
    }
}

@available(macOS 14.0, iOS 17.0, *)
private final class Transport: CKSyncEngineDelegate, @unchecked Sendable {
    let folder: URL
    let dataZone: CKRecordZone.ID
    let blobZone: CKRecordZone.ID
    let calls: Callbacks
    let container = CKContainer(identifier: containerID)
    private let lock = NSLock()
    private var engine: CKSyncEngine?
    private var running = false
    private var again = false
    private var blobsRunning = false
    private var blobsAgain = false
    private var stopped = false
    private var observer: NSObjectProtocol?

    init(folder: URL, dataZone: String, blobZone: String, calls: Callbacks) {
        self.folder = folder
        self.dataZone = CKRecordZone.ID(zoneName: dataZone)
        self.blobZone = CKRecordZone.ID(zoneName: blobZone)
        self.calls = calls
    }

    private var stateFile: URL { folder.appendingPathComponent("engine-state") }
    private var outbox: URL { folder.appendingPathComponent("outbox", isDirectory: true) }
    private var fields: URL { folder.appendingPathComponent("fields", isDirectory: true) }

    func start() {
        try? FileManager.default.createDirectory(at: fields, withIntermediateDirectories: true)
        var state: CKSyncEngine.State.Serialization?
        if let data = try? Data(contentsOf: stateFile) {
            state = try? JSONDecoder().decode(CKSyncEngine.State.Serialization.self, from: data)
        }
        let config = CKSyncEngine.Configuration(
            database: container.privateCloudDatabase, stateSerialization: state, delegate: self)
        let engine = CKSyncEngine(config)
        lock.withLock { self.engine = engine }
        // Zones are saved once, on a fresh start. Saving them again at every launch is a change of this
        // device's own in the database, which can hide other devices' newer changes from its next fetch.
        if state == nil { addZones(engine) }
        queue()
        checkAccount()
        #if os(iOS)
        let active = UIApplication.didBecomeActiveNotification
        #else
        let active = NSApplication.didBecomeActiveNotification
        #endif
        observer = NotificationCenter.default.addObserver(forName: active, object: nil, queue: nil) {
            [weak self] _ in self?.syncNow()
        }
        syncNow()
    }

    func stop() {
        calls.gate.close()
        if let observer { NotificationCenter.default.removeObserver(observer) }
        observer = nil
        let engine = lock.withLock { () -> CKSyncEngine? in
            let engine = self.engine
            self.engine = nil
            self.stopped = true
            return engine
        }
        if let engine { Task { await engine.cancelOperations() } }
    }

    private func current() -> CKSyncEngine? { lock.withLock { engine } }

    private func addZones(_ engine: CKSyncEngine) {
        engine.state.add(pendingDatabaseChanges: [
            .saveZone(CKRecordZone(zoneID: dataZone)), .saveZone(CKRecordZone(zoneID: blobZone)),
        ])
    }

    /// Adds every record in the outbox that the engine doesn't already plan to send.
    func queue() {
        guard let engine = current() else { return }
        let names = (try? FileManager.default.contentsOfDirectory(atPath: outbox.path)) ?? []
        let known = Set(engine.state.pendingRecordZoneChanges)
        let added = names.filter(validName).map {
            CKSyncEngine.PendingRecordZoneChange.saveRecord(CKRecord.ID(recordName: $0, zoneID: dataZone))
        }.filter { !known.contains($0) }
        if !added.isEmpty { engine.state.add(pendingRecordZoneChanges: added) }
    }

    /// Sends what is queued, then fetches. One run at a time; a request during a run runs once more after.
    func syncNow() {
        let start = lock.withLock { () -> Bool in
            if running {
                again = true
                return false
            }
            running = true
            return true
        }
        guard start else { return }
        Task {
            while true {
                if let engine = current() {
                    do { try await engine.sendChanges() } catch { calls.event(eventError, code(error)) }
                    do { try await engine.fetchChanges() } catch { calls.event(eventError, code(error)) }
                    await pullData()
                    blobsNow()
                }
                let more = lock.withLock { () -> Bool in
                    let more = again
                    again = false
                    if !more { running = false }
                    return more
                }
                if !more { break }
            }
        }
    }

    // MARK: the data zone

    // The data zone is fetched here, not by the engine, with a change token of its own. The engine learns
    // which zones changed from the database's list, and that list leaves out changes made from this Mac's
    // own iCloud device, so a second copy of Nura on one Mac never saw the first one's changes. The zone's
    // own list has them. The engine still sends, creates the zones and reports deleted zones and accounts.

    private var tokenFile: URL { folder.appendingPathComponent("data-token") }

    private func loadToken() -> CKServerChangeToken? {
        guard let data = try? Data(contentsOf: tokenFile) else { return nil }
        return try? NSKeyedUnarchiver.unarchivedObject(ofClass: CKServerChangeToken.self, from: data)
    }

    private func saveToken(_ token: CKServerChangeToken?) {
        guard let token else {
            calls.write { try? FileManager.default.removeItem(at: tokenFile) }
            return
        }
        if let data = try? NSKeyedArchiver.archivedData(withRootObject: token, requiringSecureCoding: true) {
            calls.write { try? data.write(to: tokenFile, options: .atomic) }
        }
    }

    /// Rust asks for the whole data zone again after a restore swapped the vault (`restore.rs`): while this
    /// file exists, a pull starts from no token and delivers this device's own saves too. It is removed
    /// after a pull that read the whole zone, if it still holds what that pull read at its start.
    private var refetchFile: URL { folder.appendingPathComponent("refetch") }

    private func refetchDone(_ asked: Data?) {
        guard let asked else { return }
        calls.write {
            guard (try? Data(contentsOf: refetchFile)) == asked else { return }
            try? FileManager.default.removeItem(at: refetchFile)
        }
    }

    /// Every change in the data zone since the saved token. Each record reaches the inbox before the token
    /// that passes it is saved, so a crash fetches it again rather than losing it.
    private func pullData() async {
        let refetch = try? Data(contentsOf: refetchFile)
        var token = refetch == nil ? loadToken() : nil
        var got: Int32 = 0
        while true {
            let page: (
                modificationResultsByID: [CKRecord.ID: Result<CKDatabase.RecordZoneChange.Modification, Error>],
                deletions: [CKDatabase.RecordZoneChange.Deletion], changeToken: CKServerChangeToken, moreComing: Bool
            )
            do {
                page = try await container.privateCloudDatabase.recordZoneChanges(
                    inZoneWith: dataZone, since: token, desiredKeys: [bytesKey], resultsLimit: 400)
            } catch let error as CKError where error.code == .changeTokenExpired && token != nil {
                token = nil
                continue
            } catch let error as CKError where error.code == .zoneNotFound {
                // With no token, the zone was never made: the engine creates it with its first send. With
                // one, this device read the zone before and it is gone now, whether or not the engine's
                // fetch reports it. Another device reset the keys and deleted it, so it isn't made again
                // here: Rust follows the reset to the new zones or asks the user to pair again. An
                // encrypted-data reset reaches the engine's fetch first, which drops the token.
                if token != nil || (refetch != nil && loadToken() != nil) {
                    calls.event(eventZoneGone, zoneDeleted)
                }
                // A zone that isn't there holds nothing to fetch again.
                refetchDone(refetch)
                return
            } catch {
                calls.event(eventError, code(error))
                return
            }
            for result in page.modificationResultsByID.values {
                guard case .success(let change) = result else { continue }
                let record = change.record
                let name = record.recordID.recordName
                guard validName(name), let data = record[bytesKey] as? Data else { continue }
                // This device's own save, coming back. Rust already has it, unless a restore replaced the vault.
                if refetch == nil, let tag = record.recordChangeTag, tag == savedTag(record.recordID) { continue }
                guard calls.deliver(name, data) else {
                    calls.event(eventError, -1)
                    return
                }
                saveFields(record)
                got += 1
            }
            token = page.changeToken
            saveToken(token)
            if !page.moreComing { break }
        }
        refetchDone(refetch)
        if got > 0 { calls.event(eventReceived, got) }
        calls.event(eventFetched, 0)
    }

    private func checkAccount() {
        container.accountStatus { [calls] status, _ in calls.event(eventAccount, Int32(status.rawValue)) }
    }

    // MARK: system fields

    private func fieldsFile(_ name: String) -> URL { fields.appendingPathComponent(name) }

    private func saveFields(_ record: CKRecord) {
        let name = record.recordID.recordName
        guard validName(name) else { return }
        let coder = NSKeyedArchiver(requiringSecureCoding: true)
        record.encodeSystemFields(with: coder)
        coder.finishEncoding()
        calls.write { try? coder.encodedData.write(to: fieldsFile(name), options: .atomic) }
    }

    private func loadRecord(_ id: CKRecord.ID) -> CKRecord {
        if let data = try? Data(contentsOf: fieldsFile(id.recordName)),
            let coder = try? NSKeyedUnarchiver(forReadingFrom: data)
        {
            coder.requiresSecureCoding = true
            if let record = CKRecord(coder: coder), record.recordID == id { return record }
        }
        return CKRecord(recordType: recordType, recordID: id)
    }

    /// The server change tag of the copy this device last saved or fetched.
    private func savedTag(_ id: CKRecord.ID) -> String? {
        guard let data = try? Data(contentsOf: fieldsFile(id.recordName)),
            let coder = try? NSKeyedUnarchiver(forReadingFrom: data)
        else { return nil }
        coder.requiresSecureCoding = true
        return CKRecord(coder: coder)?.recordChangeTag
    }

    private func dropFields(_ name: String) {
        guard validName(name) else { return }
        calls.write { try? FileManager.default.removeItem(at: fieldsFile(name)) }
    }

    private func dropAllFields() {
        saveToken(nil)
        calls.write { try? FileManager.default.removeItem(at: blobTokenFile) }
        for name in (try? FileManager.default.contentsOfDirectory(atPath: fields.path)) ?? [] where validName(name) {
            dropFields(name)
        }
    }

    // MARK: CKSyncEngineDelegate

    func handleEvent(_ event: CKSyncEngine.Event, syncEngine: CKSyncEngine) async {
        switch event {
        case .stateUpdate(let update):
            if let data = try? JSONEncoder().encode(update.stateSerialization) {
                calls.write { try? data.write(to: stateFile, options: .atomic) }
            }
        case .accountChange(let change):
            switch change.changeType {
            case .signIn:
                addZones(syncEngine)
                queue()
            case .signOut, .switchAccounts:
                // System fields belong to the old account. Every row goes again to the account in use next.
                dropAllFields()
                calls.event(eventReset, 0)
            @unknown default:
                break
            }
            checkAccount()
        case .fetchedDatabaseChanges(let changes):
            for deletion in changes.deletions where deletion.zoneID == dataZone || deletion.zoneID == blobZone {
                switch deletion.reason {
                case .purged:
                    dropAllFields()
                    calls.event(eventZoneGone, zonePurged)
                case .encryptedDataReset:
                    addZones(syncEngine)
                    dropAllFields()
                    calls.event(eventZoneGone, zoneReset)
                default:
                    // Another device reset the keys and deleted this generation's zones. They aren't made
                    // again here: Rust follows the reset to the new zones, or asks the user to pair again.
                    calls.event(eventZoneGone, deletion.zoneID == dataZone ? zoneDeleted : zoneBlobDeleted)
                }
            }
        case .fetchedRecordZoneChanges(let changes):
            var got: Int32 = 0
            for change in changes.modifications where change.record.recordID.zoneID == dataZone {
                let record = change.record
                let name = record.recordID.recordName
                guard validName(name), let data = record[bytesKey] as? Data else { continue }
                if calls.deliver(name, data) {
                    saveFields(record)
                    got += 1
                } else {
                    calls.event(eventError, -1)
                }
            }
            if got > 0 { calls.event(eventReceived, got) }
        case .sentDatabaseChanges(let sent):
            for failure in sent.failedZoneSaves { calls.event(eventError, Int32(failure.error.code.rawValue)) }
        case .sentRecordZoneChanges(let sent):
            for record in sent.savedRecords where validName(record.recordID.recordName) {
                saveFields(record)
                if let data = record[bytesKey] as? Data { calls.saved(record.recordID.recordName, data) }
            }
            var retry: [CKSyncEngine.PendingRecordZoneChange] = []
            var zoneMissing = false
            var zoneGone = false
            for failure in sent.failedRecordSaves {
                let id = failure.record.recordID
                let name = id.recordName
                guard validName(name) else { continue }
                switch failure.error.code {
                case .serverRecordChanged:
                    // The server holds a newer copy. Rust merges it and seals the row again.
                    if let server = failure.error.serverRecord, let data = server[bytesKey] as? Data,
                        calls.deliver(name, data)
                    {
                        saveFields(server)
                        name.withCString { calls.conflict($0) }
                    } else {
                        dropFields(name)
                        retry.append(.saveRecord(id))
                    }
                case .zoneNotFound where loadToken() != nil:
                    // This device read the zone before, so it was deleted: not made again here. A fetch
                    // tells why (`fetchedDatabaseChanges`, then `pullData`), and Rust decides.
                    zoneGone = true
                case .zoneNotFound:
                    zoneMissing = true
                    dropFields(name)
                    retry.append(.saveRecord(id))
                case .unknownItem:
                    dropFields(name)
                    retry.append(.saveRecord(id))
                default:
                    calls.event(eventError, Int32(failure.error.code.rawValue))
                }
            }
            if zoneMissing { addZones(syncEngine) }
            if zoneGone { syncNow() }
            if !retry.isEmpty { syncEngine.state.add(pendingRecordZoneChanges: retry) }
            if !sent.savedRecords.isEmpty { calls.event(eventSent, Int32(sent.savedRecords.count)) }
        default:
            break
        }
    }

    // MARK: the blob zone

    // Document file pieces go up and come down outside the engine, with plain requests, so a large file never
    // holds up the records, and nothing downloads an asset unless Rust asked for it (ticket 02). Rust writes
    // what to do in `blobs/out`, `blobs/want` and `blobs/drop`, and hears back through `piece`.

    private var blobs: URL { folder.appendingPathComponent("blobs", isDirectory: true) }
    private var blobTokenFile: URL { blobs.appendingPathComponent("token") }

    private func queued(_ part: String) -> [String] {
        let dir = blobs.appendingPathComponent(part, isDirectory: true)
        return ((try? FileManager.default.contentsOfDirectory(atPath: dir.path)) ?? []).filter(validName).sorted()
    }

    private func pieceID(_ name: String) -> CKRecord.ID { CKRecord.ID(recordName: name, zoneID: blobZone) }

    /// Moves pieces: what the zone holds, then uploads, deletes and downloads. One run at a time.
    func blobsNow() {
        let start = lock.withLock { () -> Bool in
            if stopped { return false }
            if blobsRunning {
                blobsAgain = true
                return false
            }
            blobsRunning = true
            return true
        }
        guard start else { return }
        Task {
            while true {
                if await self.pullBlobs() {
                    if await self.upload() {
                        if await self.deletePieces() { _ = await self.download() }
                    }
                }
                let more = lock.withLock { () -> Bool in
                    let more = blobsAgain && !stopped
                    blobsAgain = false
                    if !more { blobsRunning = false }
                    return more
                }
                if !more { break }
            }
        }
    }

    private var live: Bool { lock.withLock { !stopped } }

    /// Lists the pieces the blob zone gained or lost, without their assets.
    private func pullBlobs() async -> Bool {
        var token: CKServerChangeToken?
        if let data = try? Data(contentsOf: blobTokenFile) {
            token = try? NSKeyedUnarchiver.unarchivedObject(ofClass: CKServerChangeToken.self, from: data)
        }
        while live {
            let page: (
                modificationResultsByID: [CKRecord.ID: Result<CKDatabase.RecordZoneChange.Modification, Error>],
                deletions: [CKDatabase.RecordZoneChange.Deletion], changeToken: CKServerChangeToken, moreComing: Bool
            )
            do {
                page = try await container.privateCloudDatabase.recordZoneChanges(
                    inZoneWith: blobZone, since: token, desiredKeys: [markKey], resultsLimit: 400)
            } catch let error as CKError where error.code == .changeTokenExpired && token != nil {
                token = nil
                continue
            } catch let error as CKError where error.code == .zoneNotFound {
                // With a token, the zone was read before and is gone now. Nothing goes up until Rust knows
                // why: a key reset moves this device to new zones, and otherwise Rust drops the token and
                // every file goes up into a new blob zone.
                if token != nil {
                    calls.event(eventZoneGone, zoneBlobDeleted)
                    return false
                }
                return true
            } catch {
                calls.event(eventError, code(error))
                return false
            }
            for (id, result) in page.modificationResultsByID {
                guard case .success = result, validName(id.recordName) else { continue }
                guard calls.piece(pieceSeen, id.recordName) else { return false }
            }
            for deletion in page.deletions where validName(deletion.recordID.recordName) {
                guard calls.piece(pieceGone, deletion.recordID.recordName) else { return false }
            }
            token = page.changeToken
            if let data = try? NSKeyedArchiver.archivedData(withRootObject: page.changeToken, requiringSecureCoding: true) {
                calls.write { try? data.write(to: blobTokenFile, options: .atomic) }
            }
            if !page.moreComing { break }
        }
        return true
    }

    /// Uploads each queued piece as a new record. A piece's bytes never change for its name, so a record
    /// that is already there counts as sent, and an upload cut short and started again makes no second copy.
    private func upload() async -> Bool {
        let database = container.privateCloudDatabase
        var madeZone = false
        for name in queued("out") {
            guard live else { return false }
            let file = blobs.appendingPathComponent("out", isDirectory: true).appendingPathComponent(name)
            // Rust never writes an empty piece. One here was cut short by a crash and waits for Rust.
            guard let size = (try? FileManager.default.attributesOfItem(atPath: file.path))?[.size] as? Int,
                size > 0
            else { continue }
            let record = CKRecord(recordType: pieceType, recordID: pieceID(name))
            record[assetKey] = CKAsset(fileURL: file)
            record[markKey] = Data([1]) as CKRecordValue
            var attempt = 0
            while true {
                attempt += 1
                do {
                    let (saved, _) = try await database.modifyRecords(
                        saving: [record], deleting: [], savePolicy: .ifServerRecordUnchanged, atomically: true)
                    if case .failure(let error) = saved[record.recordID] { throw error }
                    guard calls.piece(pieceSent, name) else { return false }
                } catch let error as CKError where pieceAlreadyThere(error, record.recordID) {
                    guard calls.piece(pieceSent, name) else { return false }
                } catch let error as CKError where pieceZoneMissing(error, record.recordID)
                    && FileManager.default.fileExists(atPath: blobTokenFile.path)
                {
                    // Read before and deleted since: not made again here (see `pullBlobs`).
                    calls.event(eventZoneGone, zoneBlobDeleted)
                    return false
                } catch let error as CKError where pieceZoneMissing(error, record.recordID) && !madeZone && attempt == 1 {
                    madeZone = true
                    do {
                        _ = try await database.modifyRecordZones(saving: [CKRecordZone(zoneID: blobZone)], deleting: [])
                    } catch {
                        calls.event(eventError, code(error))
                        return false
                    }
                    continue
                } catch {
                    calls.event(eventError, code(error))
                    return false
                }
                break
            }
        }
        return true
    }

    private func inner(_ error: CKError, _ id: CKRecord.ID) -> CKError {
        if error.code == .partialFailure, let item = error.partialErrorsByItemID?[id] as? CKError { return item }
        return error
    }

    private func pieceAlreadyThere(_ error: CKError, _ id: CKRecord.ID) -> Bool {
        inner(error, id).code == .serverRecordChanged
    }

    private func pieceZoneMissing(_ error: CKError, _ id: CKRecord.ID) -> Bool {
        inner(error, id).code == .zoneNotFound
    }

    /// Deletes the pieces of purged files. A piece that is already gone counts as deleted.
    private func deletePieces() async -> Bool {
        let names = queued("drop")
        for start in stride(from: 0, to: names.count, by: 200) {
            guard live else { return false }
            let ids = names[start..<min(start + 200, names.count)].map(pieceID)
            do {
                let (_, deleted) = try await container.privateCloudDatabase.modifyRecords(
                    saving: [], deleting: ids, savePolicy: .allKeys, atomically: false)
                for id in ids {
                    var done = true
                    if case .failure(let error) = deleted[id] {
                        let code = (error as? CKError)?.code
                        done = code == .unknownItem || code == .zoneNotFound
                        if !done { calls.event(eventError, Int32((error as? CKError)?.code.rawValue ?? -1)) }
                    }
                    if done { guard calls.piece(pieceDeleted, id.recordName) else { return false } }
                }
            } catch let error as CKError where error.code == .zoneNotFound {
                for id in ids { guard calls.piece(pieceDeleted, id.recordName) else { return false } }
            } catch let error as CKError where error.code == .partialFailure {
                for id in ids {
                    let code = (error.partialErrorsByItemID?[id] as? CKError)?.code
                    if code == nil || code == .unknownItem || code == .zoneNotFound {
                        guard calls.piece(pieceDeleted, id.recordName) else { return false }
                    }
                }
            } catch {
                calls.event(eventError, code(error))
                return false
            }
        }
        return true
    }

    /// Downloads the pieces Rust asked for, a few at a time. Rust copies each one out of CloudKit's cache.
    private func download() async -> Bool {
        let names = queued("want")
        for start in stride(from: 0, to: names.count, by: 4) {
            guard live else { return false }
            let ids = names[start..<min(start + 4, names.count)].map(pieceID)
            let found: [CKRecord.ID: Result<CKRecord, Error>]
            do {
                found = try await container.privateCloudDatabase.records(for: ids, desiredKeys: [assetKey])
            } catch let error as CKError where error.code == .zoneNotFound {
                for id in ids { guard calls.piece(pieceGone, id.recordName) else { return false } }
                continue
            } catch {
                calls.event(eventError, code(error))
                return false
            }
            for id in ids {
                switch found[id] {
                case .success(let record):
                    guard let file = (record[assetKey] as? CKAsset)?.fileURL else { continue }
                    guard calls.piece(pieceGot, id.recordName, file) else {
                        calls.event(eventError, -1)
                        return false
                    }
                case .failure(let error as CKError) where error.code == .unknownItem:
                    guard calls.piece(pieceGone, id.recordName) else { return false }
                case .failure(let error):
                    calls.event(eventError, code(error))
                    return false
                case nil:
                    continue
                }
            }
        }
        return true
    }

    func nextRecordZoneChangeBatch(
        _ context: CKSyncEngine.SendChangesContext, syncEngine: CKSyncEngine
    ) async -> CKSyncEngine.RecordZoneChangeBatch? {
        let pending = syncEngine.state.pendingRecordZoneChanges.filter { context.options.scope.contains($0) }
        var records: [CKRecord] = []
        var size = 0
        var gone: [CKSyncEngine.PendingRecordZoneChange] = []
        for change in pending {
            // Nura never deletes a record. A purged row is a tombstone record.
            guard case .saveRecord(let id) = change, id.zoneID == dataZone, validName(id.recordName),
                let data = try? Data(contentsOf: outbox.appendingPathComponent(id.recordName))
            else {
                gone.append(change)
                continue
            }
            if !calls.fits(records.count, size, data.count) { break }
            let record = loadRecord(id)
            record[bytesKey] = data as CKRecordValue
            records.append(record)
            size += data.count
        }
        if !gone.isEmpty { syncEngine.state.remove(pendingRecordZoneChanges: gone) }
        if records.isEmpty { return nil }
        return CKSyncEngine.RecordZoneChangeBatch(recordsToSave: records, recordIDsToDelete: [], atomicByZone: false)
    }

    func nextFetchChangesOptions(
        _ context: CKSyncEngine.FetchChangesContext, syncEngine: CKSyncEngine
    ) async -> CKSyncEngine.FetchChangesOptions {
        // Document files stay out of this fetch, so the engine never downloads them (ticket 02). The data
        // zone is fetched by `pullData`.
        var options = context.options
        options.scope = .allExcluding([blobZone, dataZone])
        return options
    }
}

// MARK: push

/// Tao owns the app delegate and has no remote-notification methods, so they are added to its class.
/// A CloudKit push starts a fetch. The engine also fetches on its own schedule, so push is optional.
private var pushReady = false

private func addMethod(_ cls: AnyClass, _ selector: String, _ block: Any, _ types: String) {
    let imp = imp_implementationWithBlock(block)
    class_addMethod(cls, NSSelectorFromString(selector), imp, types)
}

@available(macOS 14.0, iOS 17.0, *)
private func registerForPush() {
    guard !pushReady else { return }
    pushReady = true
    #if os(iOS)
    guard let delegate = UIApplication.shared.delegate else { return }
    let cls: AnyClass = type(of: delegate)
    let token: @convention(block) (AnyObject, UIApplication, NSData) -> Void = { _, _, _ in }
    let fail: @convention(block) (AnyObject, UIApplication, NSError) -> Void = { _, _, _ in }
    let receive: @convention(block) (AnyObject, UIApplication, NSDictionary, @escaping @convention(block) (UInt) -> Void) -> Void = {
        _, _, info, done in
        if let info = info as? [AnyHashable: Any], CKNotification(fromRemoteNotificationDictionary: info) != nil {
            running?.syncNow()
        }
        done(UIBackgroundFetchResult.newData.rawValue)
    }
    addMethod(cls, "application:didRegisterForRemoteNotificationsWithDeviceToken:", token, "v@:@@")
    addMethod(cls, "application:didFailToRegisterForRemoteNotificationsWithError:", fail, "v@:@@")
    addMethod(cls, "application:didReceiveRemoteNotification:fetchCompletionHandler:", receive, "v@:@@@?")
    UIApplication.shared.registerForRemoteNotifications()
    #else
    guard let delegate = NSApp.delegate else { return }
    let cls: AnyClass = type(of: delegate)
    let token: @convention(block) (AnyObject, NSApplication, NSData) -> Void = { _, _, _ in }
    let fail: @convention(block) (AnyObject, NSApplication, NSError) -> Void = { _, _, _ in }
    let receive: @convention(block) (AnyObject, NSApplication, NSDictionary) -> Void = { _, _, info in
        if let info = info as? [AnyHashable: Any], CKNotification(fromRemoteNotificationDictionary: info) != nil {
            running?.syncNow()
        }
    }
    addMethod(cls, "application:didRegisterForRemoteNotificationsWithDeviceToken:", token, "v@:@@")
    addMethod(cls, "application:didFailToRegisterForRemoteNotificationsWithError:", fail, "v@:@@")
    addMethod(cls, "application:didReceiveRemoteNotification:", receive, "v@:@@")
    NSApp.registerForRemoteNotifications()
    #endif
}

// MARK: exports

/// The running transport. Only touched on the main queue.
@available(macOS 14.0, iOS 17.0, *)
private var running: Transport? {
    get { runningBox as? Transport }
    set { runningBox = newValue }
}
private var runningBox: AnyObject?

/// The gate of the newest transport, and a count of starts and halts, so `ns_sync_halt` can close it from
/// any thread and a start that was asked for before a halt doesn't run after it.
private let gates = NSLock()
private var liveGate: Gate?
private var gateEpoch: UInt64 = 0

/// Whether this build is signed for CloudKit. Touching CloudKit without the entitlement stops the app, so
/// nothing else here runs unless this is true.
@_cdecl("ns_sync_available")
public func nsSyncAvailable() -> Bool {
    guard #available(macOS 14.0, iOS 17.0, *) else { return false }
    #if os(macOS)
    guard let task = SecTaskCreateFromSelf(nil) else { return false }
    let services = SecTaskCopyValueForEntitlement(task, "com.apple.developer.icloud-services" as CFString, nil)
    let containers = SecTaskCopyValueForEntitlement(
        task, "com.apple.developer.icloud-container-identifiers" as CFString, nil)
    let cloudKit = (services as? [String])?.contains("CloudKit") ?? false
    return cloudKit && ((containers as? [String])?.contains(containerID) ?? false)
    #else
    // iOS has no public way to read the app's own entitlements. gen/apple/project.yml sets `NuraCloudKit`
    // in Info.plist next to the CloudKit entitlements, so the two come and go together.
    return Bundle.main.object(forInfoDictionaryKey: "NuraCloudKit") as? Bool ?? false
    #endif
}

/// Starts the engine on two zones. The folder and zone names are copied. Returns false when this build
/// can't use CloudKit or a name is not one Rust makes.
@_cdecl("ns_sync_start")
public func nsSyncStart(
    _ folder: UnsafePointer<CChar>, _ dataZone: UnsafePointer<CChar>, _ blobZone: UnsafePointer<CChar>,
    _ fetched: SyncFetched, _ sent: SyncSent, _ conflict: SyncConflict, _ event: SyncEvent,
    _ fits: SyncFits, _ blob: SyncBlob
) -> Bool {
    guard nsSyncAvailable(), #available(macOS 14.0, iOS 17.0, *) else { return false }
    let path = String(cString: folder)
    let (data, blobs) = (String(cString: dataZone), String(cString: blobZone))
    guard validName(data), validName(blobs), data != blobs else { return false }
    let gate = Gate()
    let calls = Callbacks(
        fetchedCall: fetched, sentCall: sent, conflictCall: conflict, eventCall: event, fits: fits, blobCall: blob,
        gate: gate)
    let epoch = gates.withLock { () -> UInt64 in
        liveGate?.close()
        liveGate = gate
        gateEpoch += 1
        return gateEpoch
    }
    DispatchQueue.main.async {
        running?.stop()
        running = nil
        // A halt or a later start came first: this transport would work on a folder that changed since.
        guard gates.withLock({ gateEpoch == epoch }) else { return }
        let transport = Transport(
            folder: URL(fileURLWithPath: path, isDirectory: true), dataZone: data, blobZone: blobs, calls: calls)
        running = transport
        transport.start()
        registerForPush()
    }
    return true
}

/// Stops the running transport's callbacks and folder writes before this returns, from any thread. Rust
/// calls it before a key reset replaces the sync folder; `ns_sync_start` then starts a transport on the new
/// zones. Waits only for a callback in progress, which never takes the vault.
@_cdecl("ns_sync_halt")
public func nsSyncHalt() {
    guard #available(macOS 14.0, iOS 17.0, *) else { return }
    gates.withLock {
        liveGate?.close()
        liveGate = nil
        gateEpoch += 1
    }
    DispatchQueue.main.async {
        running?.stop()
        running = nil
    }
}

@_cdecl("ns_sync_stop")
public func nsSyncStop() {
    guard #available(macOS 14.0, iOS 17.0, *) else { return }
    DispatchQueue.main.async {
        running?.stop()
        running = nil
    }
}

/// Sends what is queued, then fetches.
@_cdecl("ns_sync_now")
public func nsSyncNow() {
    guard #available(macOS 14.0, iOS 17.0, *) else { return }
    DispatchQueue.main.async { running?.syncNow() }
}

/// Document file pieces wait in `blobs/` to go up, come down or be deleted.
@_cdecl("ns_sync_blobs")
public func nsSyncBlobs() {
    guard #available(macOS 14.0, iOS 17.0, *) else { return }
    DispatchQueue.main.async { running?.blobsNow() }
}

/// The outbox has new records.
@_cdecl("ns_sync_queue")
public func nsSyncQueue() {
    guard #available(macOS 14.0, iOS 17.0, *) else { return }
    DispatchQueue.main.async {
        running?.queue()
        running?.syncNow()
    }
}

// MARK: pairing rendezvous

// QR pairing (src-tauri/src/sync/pairing.rs) meets in one zone of the private database: a hello record from
// the new device and a seal record from the member, both sealed by Rust. These calls wait for CloudKit, so
// Rust makes them off the main thread. Each returns 0 for done, 1 for "taken" (put) or "not there" (get),
// and a negated CKError code, or -1000 when CloudKit didn't answer in time.

public typealias SyncBytes = @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<UInt8>?, Int) -> Void

private final class Answer<T>: @unchecked Sendable {
    var value: T?
}

/// Runs `work` and waits for it, for 30 seconds at most.
private func waitFor<T>(_ work: @escaping @Sendable () async -> T) -> T? {
    let done = DispatchSemaphore(value: 0)
    let answer = Answer<T>()
    Task.detached {
        answer.value = await work()
        done.signal()
    }
    return done.wait(timeout: .now() + 30) == .success ? answer.value : nil
}

private func pairingRecord(_ zone: String, _ name: String) -> CKRecord.ID? {
    guard validName(zone), validName(name) else { return nil }
    return CKRecord.ID(recordName: name, zoneID: CKRecordZone.ID(zoneName: zone))
}

private func failure(_ error: Error) -> Int32 { -max(code(error), 1) }

@_cdecl("ns_pair_put")
public func nsPairPut(_ zone: UnsafePointer<CChar>, _ name: UnsafePointer<CChar>, _ data: UnsafePointer<UInt8>?, _ len: Int) -> Int32 {
    guard nsSyncAvailable(), let id = pairingRecord(String(cString: zone), String(cString: name)), let data, len > 0
    else { return -1 }
    let bytes = Data(bytes: data, count: len)
    let result = waitFor { () async -> Int32 in
        let database = CKContainer(identifier: containerID).privateCloudDatabase
        for attempt in 0..<2 {
            let record = CKRecord(recordType: recordType, recordID: id)
            record[bytesKey] = bytes as CKRecordValue
            do {
                let (saved, _) = try await database.modifyRecords(
                    saving: [record], deleting: [], savePolicy: .ifServerRecordUnchanged, atomically: true)
                switch saved[id] {
                case .success: return 0
                case .failure(let error): throw error
                case nil: return -1
                }
            } catch let error as CKError where error.code == .serverRecordChanged {
                return 1
            } catch let error as CKError where error.code == .zoneNotFound && attempt == 0 {
                do {
                    _ = try await database.modifyRecordZones(saving: [CKRecordZone(zoneID: id.zoneID)], deleting: [])
                } catch {
                    return failure(error)
                }
            } catch let error as CKError where error.code == .partialFailure {
                let inner = error.partialErrorsByItemID?[id] as? CKError
                if inner?.code == .serverRecordChanged { return 1 }
                return failure(inner ?? error)
            } catch {
                return failure(error)
            }
        }
        return -1
    }
    return result ?? -1000
}

@_cdecl("ns_pair_get")
public func nsPairGet(_ zone: UnsafePointer<CChar>, _ name: UnsafePointer<CChar>, _ context: UnsafeMutableRawPointer?, _ out: SyncBytes) -> Int32 {
    guard nsSyncAvailable(), let id = pairingRecord(String(cString: zone), String(cString: name)) else { return -1 }
    let result = waitFor { () async -> (Int32, Data?) in
        do {
            let record = try await CKContainer(identifier: containerID).privateCloudDatabase.record(for: id)
            guard let data = record[bytesKey] as? Data else { return (1, nil) }
            return (0, data)
        } catch let error as CKError where error.code == .unknownItem || error.code == .zoneNotFound {
            return (1, nil)
        } catch {
            return (failure(error), nil)
        }
    }
    guard let (status, data) = result else { return -1000 }
    if status == 0, let data {
        data.withUnsafeBytes { raw in out(context, raw.bindMemory(to: UInt8.self).baseAddress, raw.count) }
    }
    return status
}

@_cdecl("ns_pair_delete")
public func nsPairDelete(_ zone: UnsafePointer<CChar>, _ name: UnsafePointer<CChar>) -> Int32 {
    guard nsSyncAvailable(), let id = pairingRecord(String(cString: zone), String(cString: name)) else { return -1 }
    let result = waitFor { () async -> Int32 in
        do {
            let (_, deleted) = try await CKContainer(identifier: containerID).privateCloudDatabase.modifyRecords(
                saving: [], deleting: [id], savePolicy: .allKeys, atomically: true)
            if case .failure(let error) = deleted[id] { throw error }
            return 0
        } catch let error as CKError where error.code == .unknownItem || error.code == .zoneNotFound {
            return 0
        } catch let error as CKError where error.code == .partialFailure {
            let inner = error.partialErrorsByItemID?[id] as? CKError
            if inner == nil || inner?.code == .unknownItem { return 0 }
            return failure(inner ?? error)
        } catch {
            return failure(error)
        }
    }
    return result ?? -1000
}

/// Deletes every rendezvous record older than `seconds`, left by a pairing that never ended. Doesn't wait.
@_cdecl("ns_pair_sweep")
public func nsPairSweep(_ zone: UnsafePointer<CChar>, _ seconds: Int64) {
    let zoneName = String(cString: zone)
    guard nsSyncAvailable(), validName(zoneName), #available(macOS 14.0, iOS 17.0, *) else { return }
    let zoneID = CKRecordZone.ID(zoneName: zoneName)
    Task.detached {
        let database = CKContainer(identifier: containerID).privateCloudDatabase
        let cutoff = Date().addingTimeInterval(-Double(seconds))
        var token: CKServerChangeToken?
        var old: [CKRecord.ID] = []
        while true {
            guard let page = try? await database.recordZoneChanges(
                inZoneWith: zoneID, since: token, desiredKeys: [], resultsLimit: 200)
            else { return }
            for (id, result) in page.modificationResultsByID {
                if case .success(let change) = result, let made = change.record.creationDate, made < cutoff {
                    old.append(id)
                }
            }
            token = page.changeToken
            if !page.moreComing { break }
        }
        for chunk in stride(from: 0, to: old.count, by: 200) {
            let ids = Array(old[chunk..<min(chunk + 200, old.count)])
            _ = try? await database.modifyRecords(saving: [], deleting: ids, savePolicy: .allKeys, atomically: false)
        }
    }
}

/// Saves a record in a zone of the private database over whatever has that name, making the zone if it
/// isn't there. Rust uses it for the iCloud recovery record, which changes with the passphrase. Returns 0 or
/// a negated CKError code, or -1000 when CloudKit didn't answer in time.
@_cdecl("ns_record_set")
public func nsRecordSet(_ zone: UnsafePointer<CChar>, _ name: UnsafePointer<CChar>, _ data: UnsafePointer<UInt8>?, _ len: Int) -> Int32 {
    guard nsSyncAvailable(), let id = pairingRecord(String(cString: zone), String(cString: name)), let data, len > 0
    else { return -1 }
    let bytes = Data(bytes: data, count: len)
    let result = waitFor { () async -> Int32 in
        let database = CKContainer(identifier: containerID).privateCloudDatabase
        for attempt in 0..<3 {
            do {
                // The server's copy keeps its system fields, so the save changes it rather than making another.
                let record: CKRecord
                do {
                    record = try await database.record(for: id)
                } catch let error as CKError where error.code == .unknownItem {
                    record = CKRecord(recordType: recordType, recordID: id)
                }
                record[bytesKey] = bytes as CKRecordValue
                let (saved, _) = try await database.modifyRecords(
                    saving: [record], deleting: [], savePolicy: .changedKeys, atomically: true)
                if case .failure(let error) = saved[id] { throw error }
                return 0
            } catch let error as CKError where error.code == .zoneNotFound && attempt == 0 {
                do {
                    _ = try await database.modifyRecordZones(saving: [CKRecordZone(zoneID: id.zoneID)], deleting: [])
                } catch {
                    return failure(error)
                }
            } catch let error as CKError where error.code == .serverRecordChanged && attempt < 2 {
                continue
            } catch {
                return failure(error)
            }
        }
        return -1
    }
    return result ?? -1000
}

/// Deletes a zone of the private database with everything in it. A zone that is already gone counts as
/// deleted. A key reset uses it for the zones of the old generation. Returns like `ns_record_set`.
@_cdecl("ns_zone_delete")
public func nsZoneDelete(_ zone: UnsafePointer<CChar>) -> Int32 {
    let zoneName = String(cString: zone)
    guard nsSyncAvailable(), validName(zoneName) else { return -1 }
    let result = waitFor { () async -> Int32 in
        let zoneID = CKRecordZone.ID(zoneName: zoneName)
        do {
            let (_, deleted) = try await CKContainer(identifier: containerID).privateCloudDatabase.modifyRecordZones(
                saving: [], deleting: [zoneID])
            if case .failure(let error) = deleted[zoneID] { throw error }
            return 0
        } catch let error as CKError where error.code == .zoneNotFound {
            return 0
        } catch let error as CKError where error.code == .partialFailure {
            let inner = error.partialErrorsByItemID?[zoneID] as? CKError
            if inner == nil || inner?.code == .zoneNotFound { return 0 }
            return failure(inner ?? error)
        } catch {
            return failure(error)
        }
    }
    return result ?? -1000
}

/// Whether a zone of the private database is there: 1 yes, 0 no, or a negated CKError code, or -1000 when
/// CloudKit didn't answer in time. Before a device stops syncing because its zone was deleted, Rust checks
/// that the zone it uses now is really gone.
@_cdecl("ns_zone_exists")
public func nsZoneExists(_ zone: UnsafePointer<CChar>) -> Int32 {
    let zoneName = String(cString: zone)
    guard nsSyncAvailable(), validName(zoneName) else { return -1 }
    let result = waitFor { () async -> Int32 in
        do {
            _ = try await CKContainer(identifier: containerID).privateCloudDatabase.recordZone(
                for: CKRecordZone.ID(zoneName: zoneName))
            return 1
        } catch let error as CKError where error.code == .zoneNotFound || error.code == .userDeletedZone {
            return 0
        } catch {
            return failure(error)
        }
    }
    return result ?? -1000
}

/// How many records the blob zone holds, or -1 when CloudKit didn't answer. Only the two-Mac check
/// (src-tauri/src/sync/live.rs) asks, to see that a purge left no piece behind. Waits up to 30 seconds.
@_cdecl("ns_blob_count")
public func nsBlobCount(_ zone: UnsafePointer<CChar>) -> Int64 {
    let zoneName = String(cString: zone)
    guard nsSyncAvailable(), validName(zoneName), #available(macOS 14.0, iOS 17.0, *) else { return -1 }
    let zoneID = CKRecordZone.ID(zoneName: zoneName)
    let result = waitFor { () async -> Int64 in
        let database = CKContainer(identifier: containerID).privateCloudDatabase
        var token: CKServerChangeToken?
        var count: Int64 = 0
        while true {
            guard let page = try? await database.recordZoneChanges(
                inZoneWith: zoneID, since: token, desiredKeys: [], resultsLimit: 400)
            else { return -1 }
            count += Int64(page.modificationResultsByID.count)
            token = page.changeToken
            if !page.moreComing { return count }
        }
    }
    return result ?? -1
}

// MARK: device identity

// The device nonce (src-tauri/src/sync/device.rs): a random value per vault, kept in this device's
// Keychain as an item that never leaves it, never in iCloud Keychain. It holds no key.

private let nonceService = "com.chasebank87.nura.device"

private func nonceQuery(_ account: String) -> [String: Any] {
    var query: [String: Any] = [
        kSecClass as String: kSecClassGenericPassword,
        kSecAttrService as String: nonceService,
        kSecAttrAccount as String: account,
        kSecAttrSynchronizable as String: false,
    ]
    #if os(macOS)
    query[kSecUseDataProtectionKeychain as String] = true
    #endif
    return query
}

/// 0 with the nonce, 1 when there is none, -1 when this build can't use the Keychain.
@_cdecl("ns_nonce_get")
public func nsNonceGet(_ account: UnsafePointer<CChar>, _ context: UnsafeMutableRawPointer?, _ out: SyncBytes) -> Int32 {
    guard nsSyncAvailable() else { return -1 }
    var query = nonceQuery(String(cString: account))
    query[kSecReturnData as String] = true
    query[kSecMatchLimit as String] = kSecMatchLimitOne
    var found: CFTypeRef?
    switch SecItemCopyMatching(query as CFDictionary, &found) {
    case errSecSuccess:
        guard let data = found as? Data else { return -1 }
        data.withUnsafeBytes { raw in out(context, raw.bindMemory(to: UInt8.self).baseAddress, raw.count) }
        return 0
    case errSecItemNotFound:
        return 1
    default:
        return -1
    }
}

@_cdecl("ns_nonce_set")
public func nsNonceSet(_ account: UnsafePointer<CChar>, _ value: UnsafePointer<CChar>) -> Bool {
    guard nsSyncAvailable() else { return false }
    let query = nonceQuery(String(cString: account))
    let data = Data(String(cString: value).utf8)
    let update = SecItemUpdate(query as CFDictionary, [kSecValueData as String: data] as CFDictionary)
    if update == errSecSuccess { return true }
    guard update == errSecItemNotFound else { return false }
    var add = query
    add[kSecValueData as String] = data
    add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
    return SecItemAdd(add as CFDictionary, nil) == errSecSuccess
}

/// The name the user gave this device, for the device list.
@_cdecl("ns_device_name")
public func nsDeviceName(_ context: UnsafeMutableRawPointer?, _ out: SyncBytes) -> Bool {
    #if os(iOS)
    // Read on the main thread at launch (swift/ios/Session.swift). Waiting for the main thread here could
    // deadlock: callers hold the vault, and the main thread may be waiting for it to lock.
    guard let name = cachedDeviceName() else { return false }
    #else
    guard let name = Host.current().localizedName else { return false }
    #endif
    let data = Data(name.utf8)
    data.withUnsafeBytes { raw in out(context, raw.bindMemory(to: UInt8.self).baseAddress, raw.count) }
    return true
}
