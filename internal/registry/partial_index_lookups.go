package registry

const (
	pendingByDeliveryKey       = `delivery_key=? AND delivery_key!='' AND status='pending'`
	childSessionsQuery         = `SELECT id,agent_nickname FROM sessions WHERE parent_session_id=? AND parent_session_id<>'' ORDER BY id`
	inboxByUUID                = ` WHERE m.identity_id=? AND m.message_uuid=? AND m.message_uuid<>''`
	byQueue                    = `queue_id=? AND queue_id!=0`
	queuedIntents              = ` AND queue_id!=0`
	intentUUIDForQueue         = `SELECT uuid FROM delivery_intents WHERE ` + byQueue + ` ORDER BY id DESC LIMIT 1`
	queuedIntentID             = `SELECT id FROM delivery_intents WHERE ` + byQueue
	markQueuedIntent           = `UPDATE delivery_intents SET status=?1,evidence=?2,provider_key=CASE WHEN ?3!='' THEN ?3 ELSE provider_key END,accepted_at_ms=CASE WHEN ?1=?6 THEN ` + sqlNowMillis + ` ELSE accepted_at_ms END,updated_at=datetime('now') WHERE queue_id=?4 AND queue_id!=0 AND status IN (?5,?7)`
	retryQueuedIntent          = `UPDATE delivery_intents SET status=?,evidence=?,failure='',retries=retries+1,updated_at=datetime('now') WHERE ` + byQueue + ` AND status IN (?,?)`
	restartedIntentsQuery      = `SELECT id FROM delivery_intents WHERE ` + byQueue + ` AND status!=?`
	moveClaimedIntent          = `UPDATE delivery_intents SET target_session_id=?,updated_at=datetime('now') WHERE ` + byQueue
	handOverQueuedIntents      = `UPDATE delivery_intents SET target_session_id=?2,updated_at=datetime('now') WHERE queue_id IN (SELECT id FROM message_queue WHERE session_id=?1 AND status IN ('pending','inflight') AND status='pending')` + queuedIntents
	deliveryIntentsQueueIndex  = `CREATE INDEX IF NOT EXISTS delivery_intents_queue ON delivery_intents(queue_id) WHERE queue_id!=0`
	workBySession              = `session_id=? AND session_id<>''`
	workRecordsRekey           = `UPDATE OR IGNORE work_records SET session_id=?2 WHERE session_id=?1 AND session_id<>''`
	pendingKeysWithPrefixQuery = `SELECT delivery_key FROM message_queue WHERE status='pending' AND delivery_key!='' AND substr(delivery_key,1,length(?1))=?1`
)
