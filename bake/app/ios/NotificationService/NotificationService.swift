import UserNotifications

final class NotificationService: UNNotificationServiceExtension, @unchecked Sendable {
    private let lock = NSLock()
    private var show: (() -> Void)?

    override func didReceive(_ request: UNNotificationRequest, withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void) {
        let arrived = Date()
        let content = request.content
        lock.withLock { show = { contentHandler(content) } }
        guard let host = content.userInfo["host"] as? String, let pushID = content.userInfo["pushId"] as? String,
              !host.isEmpty, !pushID.isEmpty else { return finish() }
        Task {
            let settings = await UNUserNotificationCenter.current().notificationSettings()
            let alerts = PushReceipts.alerts(authorization: settings.authorizationStatus, alert: settings.alertSetting)
            let receipt = PushReceipt(host: host, pushId: pushID, receivedAt: arrived, alerts: alerts)
            // Kept first: iOS can end this service in the middle of sending.
            PushReceipts.enqueue(receipt)
            if let computer = PairedCredential.read(host: host), await PushReceipts.post([receipt], endpoint: computer.endpoint, token: computer.token) {
                PushReceipts.remove(receipt)
            }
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
