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

public typealias SyncFetched = @convention(c) (UnsafePointer<CChar>, UnsafePointer<UInt8>?, Int) -> Bool
public typealias SyncSent = @convention(c) (UnsafePointer<CChar>, UnsafePointer<UInt8>?, Int) -> Void
public typealias SyncConflict = @convention(c) (UnsafePointer<CChar>) -> Void
public typealias SyncEvent = @convention(c) (Int32, Int32) -> Void
public typealias SyncFits = @convention(c) (Int, Int, Int) -> Bool

/// A record or zone name: 64 lowercase hex digits. Nothing else becomes a file name.
private func validName(_ name: String) -> Bool {
    name.utf8.count == 64 && name.utf8.allSatisfy { ($0 >= 48 && $0 <= 57) || ($0 >= 97 && $0 <= 102) }
}

private func code(_ error: Error) -> Int32 {
    (error as? CKError).map { Int32($0.code.rawValue) } ?? -1
}

private struct Callbacks {
    let fetched: SyncFetched
    let sent: SyncSent
    let conflict: SyncConflict
    let event: SyncEvent
    let fits: SyncFits

    func deliver(_ name: String, _ data: Data) -> Bool {
        data.withUnsafeBytes { raw in
            name.withCString { fetched($0, raw.bindMemory(to: UInt8.self).baseAddress, raw.count) }
        }
    }

    func saved(_ name: String, _ data: Data) {
        data.withUnsafeBytes { raw in
            name.withCString { sent($0, raw.bindMemory(to: UInt8.self).baseAddress, raw.count) }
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
        if let observer { NotificationCenter.default.removeObserver(observer) }
        observer = nil
        let engine = lock.withLock { () -> CKSyncEngine? in
            let engine = self.engine
            self.engine = nil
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
            try? FileManager.default.removeItem(at: tokenFile)
            return
        }
        if let data = try? NSKeyedArchiver.archivedData(withRootObject: token, requiringSecureCoding: true) {
            try? data.write(to: tokenFile, options: .atomic)
        }
    }

    /// Every change in the data zone since the saved token. Each record reaches the inbox before the token
    /// that passes it is saved, so a crash fetches it again rather than losing it.
    private func pullData() async {
        var token = loadToken()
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
                // fetch reports it. Every row goes again, or the new zone would hold only later changes.
                if token != nil {
                    dropAllFields()
                    calls.event(eventZoneGone, zoneDeleted)
                }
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
                // This device's own save, coming back. Rust already has it.
                if let tag = record.recordChangeTag, tag == savedTag(record.recordID) { continue }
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
        try? coder.encodedData.write(to: fieldsFile(name), options: .atomic)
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
        try? FileManager.default.removeItem(at: fieldsFile(name))
    }

    private func dropAllFields() {
        saveToken(nil)
        for name in (try? FileManager.default.contentsOfDirectory(atPath: fields.path)) ?? [] where validName(name) {
            dropFields(name)
        }
    }

    // MARK: CKSyncEngineDelegate

    func handleEvent(_ event: CKSyncEngine.Event, syncEngine: CKSyncEngine) async {
        switch event {
        case .stateUpdate(let update):
            if let data = try? JSONEncoder().encode(update.stateSerialization) {
                try? data.write(to: stateFile, options: .atomic)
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
                dropAllFields()
                let why: Int32
                switch deletion.reason {
                case .purged: why = zonePurged
                case .encryptedDataReset: why = zoneReset
                default: why = zoneDeleted
                }
                if why != zonePurged { addZones(syncEngine) }
                calls.event(eventZoneGone, why)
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
            if !retry.isEmpty { syncEngine.state.add(pendingRecordZoneChanges: retry) }
            if !sent.savedRecords.isEmpty { calls.event(eventSent, Int32(sent.savedRecords.count)) }
        default:
            break
        }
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
    // The iOS build gets its entitlements and this check in ticket 13.
    return false
    #endif
}

/// Starts the engine on two zones. The folder and zone names are copied. Returns false when this build
/// can't use CloudKit or a name is not one Rust makes.
@_cdecl("ns_sync_start")
public func nsSyncStart(
    _ folder: UnsafePointer<CChar>, _ dataZone: UnsafePointer<CChar>, _ blobZone: UnsafePointer<CChar>,
    _ fetched: SyncFetched, _ sent: SyncSent, _ conflict: SyncConflict, _ event: SyncEvent,
    _ fits: SyncFits
) -> Bool {
    guard nsSyncAvailable(), #available(macOS 14.0, iOS 17.0, *) else { return false }
    let path = String(cString: folder)
    let (data, blobs) = (String(cString: dataZone), String(cString: blobZone))
    guard validName(data), validName(blobs), data != blobs else { return false }
    let calls = Callbacks(fetched: fetched, sent: sent, conflict: conflict, event: event, fits: fits)
    DispatchQueue.main.async {
        running?.stop()
        let transport = Transport(
            folder: URL(fileURLWithPath: path, isDirectory: true), dataZone: data, blobZone: blobs, calls: calls)
        running = transport
        transport.start()
        registerForPush()
    }
    return true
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

/// The outbox has new records.
@_cdecl("ns_sync_queue")
public func nsSyncQueue() {
    guard #available(macOS 14.0, iOS 17.0, *) else { return }
    DispatchQueue.main.async {
        running?.queue()
        running?.syncNow()
    }
}
