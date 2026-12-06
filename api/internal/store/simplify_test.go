package store

import "testing"

func TestIsSimplifyWeek(t *testing.T) {
	if isSimplifyWeek(-5, 10) {
		t.Error("small -5 reduction should not trigger")
	}
	if isSimplifyWeek(-100, -1) {
		t.Error("negative test delta should not trigger")
	}
	if !isSimplifyWeek(-20, 0) {
		t.Error("-20 src with 0 tests should trigger")
	}
	if !isSimplifyWeek(-250, 40) {
		t.Error("-250 src with +40 tests should trigger")
	}
}
