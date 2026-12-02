package registry

import "time"

// ClaimFirstDevice takes, once in a host's life, the right to pair its first
// device without asking: while no device, browser or host is paired here,
// nobody could answer an ask. It reports false once anything is paired or
// the slot was taken.
func (r *Registry) ClaimFirstDevice(now time.Time) (bool, error) {
	result, err := r.db.Exec(`UPDATE host_identity SET first_device_at=?
		WHERE id=1 AND first_device_at=''
		  AND NOT EXISTS(SELECT 1 FROM paired_devices WHERE revoked_at='')
		  AND NOT EXISTS(SELECT 1 FROM hosts)`, formatTimestamp(now))
	if err != nil {
		return false, err
	}
	claimed, err := result.RowsAffected()
	return claimed == 1, err
}

// ReleaseFirstDevice gives the slot back when the pairing it was taken for
// failed, so a host is not left with nobody able to answer.
func (r *Registry) ReleaseFirstDevice() error {
	_, err := r.db.Exec(`UPDATE host_identity SET first_device_at='' WHERE id=1`)
	return err
}
