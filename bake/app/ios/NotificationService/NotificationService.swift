import UserNotifications

final class NotificationService: UNNotificationServiceExtension, @unchecked Sendable {
    private let lock = NSLock()
    private var show: (() -> Void)?

    override func didReceive(_ request: UNNotificationRequest, withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void) {
        let arrived = Date()
        let content = request.content
        lock.withLock { show = { contentHandler(content) } }
        guard let host = content.userInfo["host"] as? String, let pushID = content.userInfo["pushId"] as? String,
              !pushID.isEmpty, let computer = PairedCredential.read(host: host) else { return finish() }
        Task {
            let settings = await UNUserNotificationCenter.current().notificationSettings()
            let alerts = PushReceipts.alerts(authorization: settings.authorizationStatus, alert: settings.alertSetting)
            await PushReceipts.send(PushReceipt(host: host, pushId: pushID, receivedAt: arrived, alerts: alerts), credential: computer)
            finish()
        }
    }

    override func serviceExtensionTimeWillExpire() {
        finish()
    }

    private func finish() {
        let show = lock.withLock {
            defer { self.show = nil }
            return self.show
        }
        show?()
    }
}
