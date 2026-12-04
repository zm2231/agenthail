package registry

const (
	pendingByDeliveryKey       = `delivery_key=? AND delivery_key!='' AND status='pending'`
	childSessionsQuery         = `SELECT id,agent_nickname FROM sessions WHERE parent_session_id=? AND parent_session_id<>'' ORDER BY id`
	inboxByUUID                = ` WHERE m.identity_id=? AND m.message_uuid=? AND m.message_uuid<>''`
	byQueue                    = `queue_id=? AND queue_id!=0`
	queuedIntents              = ` AND queue_id!=0`
	deliveryIntentsQueueIndex  = `CREATE INDEX IF NOT EXISTS delivery_intents_queue ON delivery_intents(queue_id) WHERE queue_id!=0`
	workBySession              = `session_id=? AND session_id<>''`
	workRecordsRekey           = `UPDATE OR IGNORE work_records SET session_id=?2 WHERE session_id=?1 AND session_id<>''`
	pendingKeysWithPrefixQuery = `SELECT delivery_key FROM message_queue WHERE status='pending' AND delivery_key!='' AND substr(delivery_key,1,length(?1))=?1`
)
