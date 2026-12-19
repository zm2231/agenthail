package ledger

// SQLite reads a partial index only when the query itself excludes the rows the index leaves out; a bound value never does.
const (
	byRef    = `project_key=? AND ref<>'' AND ref=?`
	byOrigin = `project_key=? AND actor_host_id=? AND origin_seq>0 AND origin_seq=?`
)
