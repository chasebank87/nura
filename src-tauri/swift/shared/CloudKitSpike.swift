// THROWAWAY: M0 ticket 02 CloudKit spike. Never merged.
// Starts a CKSyncEngine on the private database of iCloud.com.chasebank87.nura, creates two zones,
// saves and fetches opaque Bytes records, and logs engine events and push arrivals under the
// os_log subsystem "nura.spike". Read with:
//   log show --last 10m --info --debug --predicate 'subsystem == "nura.spike"'
import CloudKit
import Foundation
import ObjectiveC
import os
#if os(iOS)
import UIKit
private let basePlatform = "ios"
#else
import AppKit
private let basePlatform = "mac"
#endif
/// NURA_CK_TAG gives a second process on the same Mac its own name and engine state (push test).
private let tag = ProcessInfo.processInfo.environment["NURA_CK_TAG"]
private let platform = tag.map { "\(basePlatform)-\($0)" } ?? basePlatform

private let log = Logger(subsystem: "nura.spike", category: "ck")
private let containerID = "iCloud.com.chasebank87.nura"
private let zoneA = CKRecordZone.ID(zoneName: "spike-a")
/// The "blob" zone: holds a CKAsset record for the asset-skip test.
private let zoneB = CKRecordZone.ID(zoneName: "spike-b")

private func say(_ text: String) {
    log.notice("\(text, privacy: .public)")
}

private func describe(_ error: Error?) -> String {
    guard let error else { return "nil" }
    if let ck = error as? CKError {
        var parts = ["CKError(\(ck.code.rawValue) \(ck.code))"]
        if let after = ck.retryAfterSeconds { parts.append("retryAfter=\(after)") }
        if let partial = ck.partialErrorsByItemID {
            var codes: [Int: Int] = [:]
            for (_, e) in partial { codes[(e as? CKError)?.code.rawValue ?? -1, default: 0] += 1 }
            parts.append("partial=\(codes)")
        }
        parts.append(ck.localizedDescription)
        return parts.joined(separator: " ")
    }
    return "\(error)"
}

private let iso = ISO8601DateFormatter()

@available(macOS 14.0, iOS 17.0, *)
final class Spike: CKSyncEngineDelegate, @unchecked Sendable {
    static let shared = Spike()

    let container = CKContainer(identifier: containerID)
    var engine: CKSyncEngine!
    /// Bytes waiting to be sent, by record ID.
    private var outbox: [CKRecord.ID: (Data, URL?)] = [:]
    private let lock = NSLock()
    private var batchCalls = 0
    private var excludeBlobZone = false

    private var dir: URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let dir = base.appendingPathComponent(tag.map { "nura-ck-spike-\($0)" } ?? "nura-ck-spike", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }
    private var stateFile: URL { dir.appendingPathComponent("engine-state.json") }

    func start() {
        say("spike start platform=\(platform) bundle=\(Bundle.main.bundleIdentifier ?? "-")")
        container.accountStatus { status, error in
            say("accountStatus=\(status.rawValue) (\(String(describing: status))) error=\(describe(error))")
        }
        var state: CKSyncEngine.State.Serialization?
        if let data = try? Data(contentsOf: stateFile) {
            state = try? JSONDecoder().decode(CKSyncEngine.State.Serialization.self, from: data)
        }
        say("engine init stateRestored=\(state != nil)")
        let config = CKSyncEngine.Configuration(database: container.privateCloudDatabase,
                                                stateSerialization: state, delegate: self)
        engine = CKSyncEngine(config)
        engine.state.add(pendingDatabaseChanges: [.saveZone(CKRecordZone(zoneID: zoneA)),
                                                  .saveZone(CKRecordZone(zoneID: zoneB))])
        hello(reason: "launch")
        // One asset record in the blob zone, for the asset-skip test.
        let assetFile = dir.appendingPathComponent("asset-\(platform).bin")
        try? Data(repeating: 0xAB, count: 256 * 1024).write(to: assetFile)
        queue(CKRecord.ID(recordName: "asset-\(platform)", zoneID: zoneB), Data("asset holder".utf8), asset: assetFile)
        if ProcessInfo.processInfo.environment["NURA_CK_ONESHOT"] == "1" {
            // Push test sender: save one hello, then quit.
            Task {
                do { try await self.engine.sendChanges(); say("oneshot sendChanges done") }
                catch { say("oneshot sendChanges error \(describe(error))") }
                exit(0)
            }
            return
        }
        Task {
            do { try await self.engine.sendChanges(); say("manual sendChanges done") }
            catch { say("manual sendChanges error \(describe(error))") }
            do { try await self.engine.fetchChanges(); say("manual fetchChanges done") }
            catch { say("manual fetchChanges error \(describe(error))") }
            await self.assetSkipTest()
            if ProcessInfo.processInfo.environment["NURA_CK_LIMITS"] == "1" {
                await self.limitsTest()
            }
        }
        // Poll so the two-way test works even without push. A push-driven fetch shows up as a
        // willFetchChanges with reason=scheduled and no "poll" line before it.
        let seconds = Double(ProcessInfo.processInfo.environment["NURA_CK_POLL"] ?? "30") ?? 30
        if seconds > 0 {
            Timer.scheduledTimer(withTimeInterval: seconds, repeats: true) { _ in
                say("poll fetch")
                Task { try? await self.engine.sendChanges(); try? await self.engine.fetchChanges() }
            }
        }
        #if os(iOS)
        let active = UIApplication.didBecomeActiveNotification
        #else
        let active = NSApplication.didBecomeActiveNotification
        #endif
        NotificationCenter.default.addObserver(forName: active, object: nil, queue: .main) { _ in
            self.hello(reason: "foreground")
            Task { try? await self.engine.sendChanges(); try? await self.engine.fetchChanges() }
        }
    }

    func hello(reason: String) {
        let now = iso.string(from: Date())
        let id = CKRecord.ID(recordName: "hello-\(platform)-\(UUID().uuidString.prefix(8))", zoneID: zoneA)
        say("hello queued id=\(id.recordName) savedAt=\(now) reason=\(reason)")
        queue(id, Data("\(platform)|\(now)".utf8))
    }

    func queue(_ id: CKRecord.ID, _ bytes: Data, asset: URL? = nil) {
        lock.withLock { outbox[id] = (bytes, asset) }
        engine.state.add(pendingRecordZoneChanges: [.saveRecord(id)])
    }

    // MARK: delegate

    func handleEvent(_ event: CKSyncEngine.Event, syncEngine: CKSyncEngine) async {
        switch event {
        case .stateUpdate(let update):
            if let data = try? JSONEncoder().encode(update.stateSerialization) {
                try? data.write(to: stateFile)
            }
            say("event stateUpdate")
        case .accountChange(let change):
            say("event accountChange \(change.changeType)")
            if case .signIn = change.changeType {
                // Pending changes added before the account was known are re-added.
                syncEngine.state.add(pendingDatabaseChanges: [.saveZone(CKRecordZone(zoneID: zoneA)),
                                                              .saveZone(CKRecordZone(zoneID: zoneB))])
                let ids = lock.withLock { Array(outbox.keys) }
                syncEngine.state.add(pendingRecordZoneChanges: ids.map { .saveRecord($0) })
                say("signIn: re-queued \(ids.count) records")
            }
        case .fetchedDatabaseChanges(let changes):
            say("event fetchedDatabaseChanges modified=\(changes.modifications.map { $0.zoneID.zoneName }) deleted=\(changes.deletions.map { $0.zoneID.zoneName })")
        case .fetchedRecordZoneChanges(let changes):
            for mod in changes.modifications {
                let record = mod.record
                let bytes = record["bytes"] as? Data ?? Data()
                var line = "fetched record zone=\(record.recordID.zoneID.zoneName) id=\(record.recordID.recordName) bytes=\(bytes.count)"
                if let text = String(data: bytes.prefix(64), encoding: .utf8), text.contains("|") {
                    let parts = text.split(separator: "|")
                    if parts.count == 2, let at = iso.date(from: String(parts[1])) {
                        line += " from=\(parts[0]) latency=\(String(format: "%.1f", Date().timeIntervalSince(at)))s"
                    }
                }
                if let asset = record["file"] as? CKAsset {
                    let path = asset.fileURL?.path ?? "nil"
                    let exists = asset.fileURL.map { FileManager.default.fileExists(atPath: $0.path) } ?? false
                    line += " asset.fileURL=\(path) downloaded=\(exists)"
                }
                say(line)
            }
            for del in changes.deletions {
                say("fetched deletion zone=\(del.recordID.zoneID.zoneName) id=\(del.recordID.recordName)")
            }
        case .sentDatabaseChanges(let sent):
            say("event sentDatabaseChanges savedZones=\(sent.savedZones.map { $0.zoneID.zoneName }) failed=\(sent.failedZoneSaves.map { "\($0.zone.zoneID.zoneName):\(describe($0.error))" })")
        case .sentRecordZoneChanges(let sent):
            var codes: [String: Int] = [:]
            for failure in sent.failedRecordSaves { codes[describe(failure.error), default: 0] += 1 }
            say("event sentRecordZoneChanges saved=\(sent.savedRecords.count) deleted=\(sent.deletedRecordIDs.count) failedSaves=\(sent.failedRecordSaves.count) failedDeletes=\(sent.failedRecordDeletes.count) errors=\(codes)")
            lock.withLock { for r in sent.savedRecords { outbox[r.recordID] = nil } }
            for failure in sent.failedRecordSaves where failure.error.code == .zoneNotFound {
                syncEngine.state.add(pendingDatabaseChanges: [.saveZone(CKRecordZone(zoneID: failure.record.recordID.zoneID))])
                syncEngine.state.add(pendingRecordZoneChanges: [.saveRecord(failure.record.recordID)])
            }
        case .willFetchChanges(let e):
            say("event willFetchChanges \(e)")
        case .willFetchRecordZoneChanges(let e):
            say("event willFetchRecordZoneChanges zone=\(e.zoneID.zoneName)")
        case .didFetchRecordZoneChanges(let e):
            say("event didFetchRecordZoneChanges zone=\(e.zoneID.zoneName) error=\(describe(e.error))")
        case .didFetchChanges:
            say("event didFetchChanges")
        case .willSendChanges(let e):
            say("event willSendChanges reason=\(e.context.reason == .scheduled ? "scheduled" : "manual")")
        case .didSendChanges(let e):
            say("event didSendChanges reason=\(e.context.reason == .scheduled ? "scheduled" : "manual")")
        @unknown default:
            say("event unknown \(event)")
        }
    }

    func nextRecordZoneChangeBatch(_ context: CKSyncEngine.SendChangesContext,
                                   syncEngine: CKSyncEngine) async -> CKSyncEngine.RecordZoneChangeBatch? {
        let pending = syncEngine.state.pendingRecordZoneChanges.filter { context.options.scope.contains($0) }
        guard !pending.isEmpty else { return nil }
        if ProcessInfo.processInfo.environment["NURA_CK_ATOMIC"] == "1" {
            // Hand-built batch: every pending save in one atomicByZone batch, ignoring size.
            let records: [CKRecord] = pending.compactMap { change in
                guard case .saveRecord(let id) = change, let (bytes, _) = self.lock.withLock({ self.outbox[id] }) else { return nil }
                let record = CKRecord(recordType: "Blob", recordID: id)
                record["bytes"] = bytes as CKRecordValue
                return record
            }
            batchCalls += 1
            say("nextRecordZoneChangeBatch(manual atomic) call=\(batchCalls) pending=\(pending.count) batch.save=\(records.count) bytes=\(records.count * 65_536)")
            return records.isEmpty ? nil : CKSyncEngine.RecordZoneChangeBatch(recordsToSave: records, atomicByZone: true)
        }
        let batch = await CKSyncEngine.RecordZoneChangeBatch(pendingChanges: pending) { id in
            guard let (bytes, asset) = self.lock.withLock({ self.outbox[id] }) else {
                syncEngine.state.remove(pendingRecordZoneChanges: [.saveRecord(id)])
                return nil
            }
            let record = CKRecord(recordType: "Blob", recordID: id)
            record["bytes"] = bytes as CKRecordValue
            if let asset { record["file"] = CKAsset(fileURL: asset) }
            return record
        }
        batchCalls += 1
        let size = batch?.recordsToSave.reduce(0) { $0 + (($1["bytes"] as? Data)?.count ?? 0) } ?? 0
        say("nextRecordZoneChangeBatch call=\(batchCalls) reason=\(context.reason == .scheduled ? "scheduled" : "manual") pending=\(pending.count) batch.save=\(batch?.recordsToSave.count ?? 0) batch.delete=\(batch?.recordIDsToDelete.count ?? 0) bytes=\(size) atomicByZone=\(batch?.atomicByZone ?? false)")
        return batch
    }

    func nextFetchChangesOptions(_ context: CKSyncEngine.FetchChangesContext,
                                 syncEngine: CKSyncEngine) async -> CKSyncEngine.FetchChangesOptions {
        var options = context.options
        if excludeBlobZone {
            options.scope = .allExcluding([zoneB])
        }
        say("nextFetchChangesOptions reason=\(context.reason == .scheduled ? "scheduled" : "manual") excludeBlobZone=\(excludeBlobZone)")
        return options
    }

    // MARK: asset skip

    /// CKSyncEngine has no desiredKeys. Check (1) whether a fetch can exclude the blob zone, and
    /// (2) the fallback: CKFetchRecordZoneChangesOperation with desiredKeys that leave out "file".
    func assetSkipTest() async {
        say("assetSkip: engine API has FetchChangesOptions.scope and prioritizedZoneIDs only, no desiredKeys")
        // Fallback: plain operation on the blob zone without the asset key.
        let db = container.privateCloudDatabase
        do {
            let result = try await db.recordZoneChanges(inZoneWith: zoneB, since: nil, desiredKeys: ["bytes"])
            for (id, r) in result.modificationResultsByID {
                if case .success(let mod) = r {
                    say("assetSkip fallback id=\(id.recordName) keys=\(mod.record.allKeys()) hasFile=\(mod.record["file"] != nil)")
                }
            }
            let full = try await db.recordZoneChanges(inZoneWith: zoneB, since: nil, desiredKeys: nil)
            for (id, r) in full.modificationResultsByID {
                if case .success(let mod) = r, let asset = mod.record["file"] as? CKAsset {
                    let exists = asset.fileURL.map { FileManager.default.fileExists(atPath: $0.path) } ?? false
                    say("assetSkip fullFetch id=\(id.recordName) keys=\(mod.record.allKeys()) asset.downloaded=\(exists)")
                }
            }
        } catch {
            say("assetSkip fallback error \(describe(error))")
        }
        // Engine path: a second engine with no saved state fetches everything from scratch, once
        // with the blob zone excluded. Development environment allows two engines on one database.
        excludeBlobZone = true
        let probe = ProbeEngine(container: container)
        await probe.run()
        excludeBlobZone = false
    }

    // MARK: limits

    func limitsTest() async {
        say("limits: start")
        // 1. Through the engine: 250 records x 64 KiB in one pending set.
        var gen = SystemRandomNumberGenerator()
        // Random bytes, like ciphertext, so nothing compresses.
        let blob = Data((0..<65_536).map { _ in UInt8.random(in: 0...255, using: &gen) })
        var ids: [CKRecord.ID] = []
        for i in 0..<250 {
            let id = CKRecord.ID(recordName: "limit-\(platform)-\(i)", zoneID: zoneA)
            ids.append(id)
            lock.withLock { outbox[id] = (blob, nil) }
        }
        engine.state.add(pendingRecordZoneChanges: ids.map { .saveRecord($0) })
        let t0 = Date()
        batchCalls = 0
        do { try await engine.sendChanges(); say("limits engine send done in \(String(format: "%.1f", Date().timeIntervalSince(t0)))s batchCalls=\(batchCalls)") }
        catch { say("limits engine send error \(describe(error))") }

        // 2. Raw CKModifyRecordsOperation, to see the server's per-request limits directly.
        let db = container.privateCloudDatabase
        for count in [250, 125, 100, 80, 62, 31] {
            let records = (0..<count).map { i -> CKRecord in
                let r = CKRecord(recordType: "Blob", recordID: CKRecord.ID(recordName: "raw-\(platform)-\(count)-\(i)", zoneID: zoneA))
                r["bytes"] = blob as CKRecordValue
                return r
            }
            do {
                let t = Date()
                let result = try await db.modifyRecords(saving: records, deleting: [], savePolicy: .allKeys, atomically: true)
                var ok = 0
                var codes: [String: Int] = [:]
                for r in result.saveResults.values {
                    switch r {
                    case .success: ok += 1
                    case .failure(let e): codes[describe(e).prefix(160).description, default: 0] += 1
                    }
                }
                say("limits raw count=\(count) bytes=\(count * 65_536) ok=\(ok) failures=\(codes) in \(String(format: "%.1f", Date().timeIntervalSince(t)))s")
            } catch {
                say("limits raw count=\(count) bytes=\(count * 65_536) error \(describe(error))")
            }
        }
        // 3. Record size limit for a single record.
        for size in [1_000_000, 1_048_576, 1_100_000, 2_000_000, 5_000_000] {
            let r = CKRecord(recordType: "Blob", recordID: CKRecord.ID(recordName: "big-\(platform)-\(size)", zoneID: zoneA))
            r["bytes"] = Data((0..<size).map { _ in UInt8.random(in: 0...255, using: &gen) }) as CKRecordValue
            do {
                _ = try await db.modifyRecords(saving: [r], deleting: [], savePolicy: .allKeys, atomically: true)
                say("limits single size=\(size) ok")
            } catch {
                say("limits single size=\(size) error \(describe(error))")
            }
        }
        // 4. Many tiny records in one raw request (record-count limit).
        for count in [400, 401] {
            let records = (0..<count).map { i -> CKRecord in
                let r = CKRecord(recordType: "Blob", recordID: CKRecord.ID(recordName: "tiny-\(platform)-\(count)-\(i)", zoneID: zoneA))
                r["bytes"] = Data([1, 2, 3]) as CKRecordValue
                return r
            }
            do {
                _ = try await db.modifyRecords(saving: records, deleting: [], savePolicy: .allKeys, atomically: true)
                say("limits tiny count=\(count) ok")
            } catch {
                say("limits tiny count=\(count) error \(describe(error))")
            }
        }
        // Clean up: delete everything this test wrote, in small requests.
        var all: [CKRecord.ID] = ids
        for count in [250, 125, 100, 80, 62, 31] {
            all += (0..<count).map { CKRecord.ID(recordName: "raw-\(platform)-\(count)-\($0)", zoneID: zoneA) }
        }
        for size in [1_000_000, 1_048_576, 1_100_000, 2_000_000, 5_000_000] {
            all.append(CKRecord.ID(recordName: "big-\(platform)-\(size)", zoneID: zoneA))
        }
        for count in [400, 401] {
            all += (0..<count).map { CKRecord.ID(recordName: "tiny-\(platform)-\(count)-\($0)", zoneID: zoneA) }
        }
        var deleted = 0
        for start in stride(from: 0, to: all.count, by: 200) {
            let chunk = Array(all[start..<min(start + 200, all.count)])
            if let r = try? await db.modifyRecords(saving: [], deleting: chunk, savePolicy: .allKeys, atomically: false) {
                deleted += r.deleteResults.values.filter { if case .success = $0 { return true }; return false }.count
            }
        }
        say("limits: cleanup deleted=\(deleted) of \(all.count)")
    }
}

/// A second, stateless engine (no delegate state saved) that fetches the whole database once,
/// excluding the blob zone, to show whether a zone can be left out of an engine fetch.
@available(macOS 14.0, iOS 17.0, *)
final class ProbeEngine: CKSyncEngineDelegate, @unchecked Sendable {
    var engine: CKSyncEngine!
    var zonesSeen: Set<String> = []
    init(container: CKContainer) {
        var config = CKSyncEngine.Configuration(database: container.privateCloudDatabase, stateSerialization: nil, delegate: self)
        config.automaticallySync = false
        engine = CKSyncEngine(config)
    }
    func run() async {
        do {
            try await engine.fetchChanges(.init(scope: .allExcluding([zoneB])))
            say("probe: fetch with scope allExcluding(spike-b) done; zones with records=\(zonesSeen.sorted())")
        } catch {
            say("probe: fetch error \(describe(error))")
        }
    }
    func handleEvent(_ event: CKSyncEngine.Event, syncEngine: CKSyncEngine) async {
        switch event {
        case .fetchedRecordZoneChanges(let changes):
            for mod in changes.modifications {
                zonesSeen.insert(mod.record.recordID.zoneID.zoneName)
                if mod.record["file"] != nil { say("probe: got asset record \(mod.record.recordID.recordName) despite exclusion") }
            }
        case .willFetchRecordZoneChanges(let e):
            say("probe: willFetchRecordZoneChanges zone=\(e.zoneID.zoneName)")
        default: break
        }
    }
    func nextRecordZoneChangeBatch(_ context: CKSyncEngine.SendChangesContext, syncEngine: CKSyncEngine) async -> CKSyncEngine.RecordZoneChangeBatch? { nil }
}

// MARK: push registration without the app delegate's help

private func addMethod(_ cls: AnyClass, _ name: String, _ block: Any, _ types: String) {
    let sel = NSSelectorFromString(name)
    let imp = imp_implementationWithBlock(block)
    let added = class_addMethod(cls, sel, imp, types)
    say("push: class_addMethod \(name) on \(NSStringFromClass(cls)) added=\(added)")
}

private func registerForPush() {
    #if os(iOS)
    guard let delegate = UIApplication.shared.delegate else { say("push: no app delegate"); return }
    let cls: AnyClass = type(of: delegate)
    say("push: app delegate class=\(NSStringFromClass(cls)) respondsToDidReceive=\(delegate.responds(to: NSSelectorFromString("application:didReceiveRemoteNotification:fetchCompletionHandler:")))")
    let token: @convention(block) (AnyObject, UIApplication, NSData) -> Void = { _, _, data in
        say("push: didRegisterForRemoteNotifications token=\((data as Data).count) bytes")
    }
    let fail: @convention(block) (AnyObject, UIApplication, NSError) -> Void = { _, _, error in
        say("push: didFailToRegisterForRemoteNotifications \(error)")
    }
    let receive: @convention(block) (AnyObject, UIApplication, NSDictionary, @escaping @convention(block) (UInt) -> Void) -> Void = { _, _, info, done in
        say("push: didReceiveRemoteNotification \(info)")
        if let note = CKNotification(fromRemoteNotificationDictionary: info as! [AnyHashable: Any]) {
            say("push: CKNotification type=\(note.notificationType.rawValue) subscriptionID=\(note.subscriptionID ?? "-")")
        }
        done(UIBackgroundFetchResult.newData.rawValue)
    }
    addMethod(cls, "application:didRegisterForRemoteNotificationsWithDeviceToken:", token, "v@:@@")
    addMethod(cls, "application:didFailToRegisterForRemoteNotificationsWithError:", fail, "v@:@@")
    addMethod(cls, "application:didReceiveRemoteNotification:fetchCompletionHandler:", receive, "v@:@@@?")
    UIApplication.shared.registerForRemoteNotifications()
    say("push: registerForRemoteNotifications called isRegistered=\(UIApplication.shared.isRegisteredForRemoteNotifications)")
    #else
    guard let delegate = NSApp.delegate else { say("push: no app delegate"); return }
    let cls: AnyClass = type(of: delegate)
    say("push: app delegate class=\(NSStringFromClass(cls))")
    let token: @convention(block) (AnyObject, NSApplication, NSData) -> Void = { _, _, data in
        say("push: didRegisterForRemoteNotifications token=\((data as Data).count) bytes")
    }
    let fail: @convention(block) (AnyObject, NSApplication, NSError) -> Void = { _, _, error in
        say("push: didFailToRegisterForRemoteNotifications \(error)")
    }
    let receive: @convention(block) (AnyObject, NSApplication, NSDictionary) -> Void = { _, _, info in
        say("push: didReceiveRemoteNotification \(info)")
        if let note = CKNotification(fromRemoteNotificationDictionary: info as! [AnyHashable: Any]) {
            say("push: CKNotification type=\(note.notificationType.rawValue) subscriptionID=\(note.subscriptionID ?? "-")")
        }
    }
    addMethod(cls, "application:didRegisterForRemoteNotificationsWithDeviceToken:", token, "v@:@@")
    addMethod(cls, "application:didFailToRegisterForRemoteNotificationsWithError:", fail, "v@:@@")
    addMethod(cls, "application:didReceiveRemoteNotification:", receive, "v@:@@")
    NSApp.registerForRemoteNotifications()
    say("push: registerForRemoteNotifications called isRegistered=\(NSApp.isRegisteredForRemoteNotifications)")
    #endif
}

/// Called from Rust setup. mode 0: engine only (pushes left to the engine). mode 1: also register
/// for remote notifications from Swift and log what the app delegate receives.
@_cdecl("ns_ck_spike_start")
public func nsCkSpikeStart(_ mode: Int32) {
    DispatchQueue.main.async {
        guard #available(macOS 14.0, iOS 17.0, *) else { say("spike needs macOS 14 / iOS 17"); return }
        say("ns_ck_spike_start mode=\(mode)")
        Spike.shared.start()
        if mode == 1 {
            // The app delegate exists once the run loop is going.
            DispatchQueue.main.asyncAfter(deadline: .now() + 1) { registerForPush() }
        }
    }
}
