package registry

import (
	"database/sql"
	"errors"
)

// CatalogRowChange is a session whose catalog row a presentation input
// changed since the row was last restated.
type CatalogRowChange struct {
	Seq       int64
	SessionID string
}

// CatalogRowStored is what restating a local row starts from: its stored
// projection and the session's own name and alias.
type CatalogRowStored struct {
	Found       bool
	Fingerprint string
	Name        string
	Alias       string
}

func (r *Registry) CatalogRowChanges(limit int) ([]CatalogRowChange, error) {
	return queryRows(r.read, nil, func(row rowScanner) (CatalogRowChange, error) {
		var change CatalogRowChange
		err := row.Scan(&change.Seq, &change.SessionID)
		return change, err
	}, `SELECT seq,session_id FROM catalog_row_changes ORDER BY seq LIMIT ?`, limit)
}

// ClearCatalogRowChange drops the change at seq. A change queued again since
// has a later seq and stays.
func (r *Registry) ClearCatalogRowChange(seq int64) error {
	_, err := r.db.Exec(`DELETE FROM catalog_row_changes WHERE seq=?`, seq)
	return err
}

// CatalogRowStored reads a row of this host's to restate. A paired host's
// row, or a session without a row, reads as not found.
func (r *Registry) CatalogRowStored(sessionID string) (CatalogRowStored, error) {
	stored := CatalogRowStored{}
	err := r.read.QueryRow(`SELECT cs.projection_fingerprint,s.name,COALESCE(a.name,'') FROM catalog_sessions cs JOIN sessions s ON s.id=cs.session_id
		LEFT JOIN aliases a ON a.session_id=s.id WHERE cs.session_id=? AND s.host_id=''`, sessionID).Scan(&stored.Fingerprint, &stored.Name, &stored.Alias)
	if errors.Is(err, sql.ErrNoRows) {
		return stored, nil
	}
	stored.Found = err == nil && stored.Fingerprint != ""
	return stored, err
}
