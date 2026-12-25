package gateway

import (
	"encoding/json"
	"errors"
	"netgo/internal/model"
)

const MaxLeases = 1024
const MaxPolicyBytes = 1 << 20

var ErrCapacity = errors.New("gateway_capacity_exceeded")

// EncodePolicy validates before applying and returns the exact IPC representation.
func EncodePolicy(leases []model.Lease) ([]byte, error) {
	if len(leases) > MaxLeases {
		return nil, ErrCapacity
	}
	data, err := json.Marshal(leases)
	if err != nil {
		return nil, err
	}
	if len(data) > MaxPolicyBytes {
		return nil, ErrCapacity
	}
	return data, nil
}

func ValidateCapacity(leases []model.Lease) error {
	_, err := EncodePolicy(leases)
	return err
}
