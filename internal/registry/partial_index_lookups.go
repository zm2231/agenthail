package registry

const (
	pendingByDeliveryKey  = `delivery_key=? AND delivery_key!='' AND status='pending'`
	childSessionsQuery    = `SELECT id,agent_nickname FROM sessions WHERE parent_session_id=? AND parent_session_id<>'' ORDER BY id`
	inboxByUUID           = ` WHERE m.identity_id=? AND m.message_uuid=? AND m.message_uuid<>''`
	idleCompactionByQueue = `queue_id=? AND queue_id!=0`
	workBySession         = `session_id=? AND session_id<>''`
)
