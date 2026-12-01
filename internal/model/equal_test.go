package model

import (
	"reflect"
	"testing"
	"time"
)

// Adding a persisted field without extending a handwritten comparator must fail
// here, rather than silently dropping that field's updates in the store.
func TestRecordEqualityObservesEveryField(t *testing.T) {
	for _, record := range []any{User{}, Resource{}, Device{}, Lease{}, Credential{}, Operation{}, Host{}, RemoteGrant{}, RemoteSession{}, RemoteOperation{}, State{}} {
		kind := reflect.TypeOf(record)
		for i := 0; i < kind.NumField(); i++ {
			t.Run(kind.Name()+"/"+kind.Field(i).Name, func(t *testing.T) {
				zero, changed := reflect.Zero(kind), reflect.New(kind).Elem()
				nonzero(t, changed.Field(i))
				if changed.MethodByName("Equal").Call([]reflect.Value{zero})[0].Bool() {
					t.Fatal("field change is invisible to persistence")
				}
			})
		}
	}
}

func nonzero(t *testing.T, value reflect.Value) {
	t.Helper()
	if value.Type() == reflect.TypeOf(time.Time{}) {
		value.Set(reflect.ValueOf(time.Unix(1, 0)))
		return
	}
	switch value.Kind() {
	case reflect.String:
		value.SetString("changed")
	case reflect.Bool:
		value.SetBool(true)
	case reflect.Int, reflect.Int64:
		value.SetInt(1)
	case reflect.Uint, reflect.Uint8, reflect.Uint16, reflect.Uint32, reflect.Uint64:
		value.SetUint(1)
	case reflect.Struct:
		nonzero(t, value.Field(0))
	case reflect.Pointer:
		value.Set(reflect.New(value.Type().Elem()))
		nonzero(t, value.Elem())
	case reflect.Slice:
		value.Set(reflect.MakeSlice(value.Type(), 1, 1))
		nonzero(t, value.Index(0))
	case reflect.Map:
		value.Set(reflect.MakeMap(value.Type()))
		item := reflect.New(value.Type().Elem()).Elem()
		nonzero(t, item)
		value.SetMapIndex(reflect.ValueOf("changed"), item)
	default:
		t.Fatalf("unsupported field %v; add an equality case", value.Type())
	}
}
