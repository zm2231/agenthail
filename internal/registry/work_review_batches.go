package registry

import "time"

// OpenReviewBatch reports whether this call opened the person's review batch for a project; a batch stays open, and pushes no more, until CloseReviewBatch sees it empty.
func (r *Registry) OpenReviewBatch(projectKey string, at time.Time) (bool, error) {
	result, err := r.db.Exec(`INSERT OR IGNORE INTO work_review_batches(project_key, opened_at_ms) VALUES (?,?)`, projectKey, at.UnixMilli())
	if err != nil {
		return false, err
	}
	n, err := result.RowsAffected()
	return n == 1, err
}

func (r *Registry) CloseReviewBatch(projectKey string) error {
	_, err := r.db.Exec(`DELETE FROM work_review_batches WHERE project_key=?`, projectKey)
	return err
}

func (r *Registry) OpenReviewBatches() ([]string, error) {
	rows, err := r.db.Query(`SELECT project_key FROM work_review_batches ORDER BY project_key`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var keys []string
	for rows.Next() {
		var key string
		if err := rows.Scan(&key); err != nil {
			return nil, err
		}
		keys = append(keys, key)
	}
	return keys, rows.Err()
}
