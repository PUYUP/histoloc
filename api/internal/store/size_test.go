package store

import "testing"

func TestGiantShare(t *testing.T) {
	if got := giantShare(0, 0); got != 0 {
		t.Errorf("giantShare(0, 0) = %v, want 0", got)
	}
	if got := giantShare(3, 100); got != 0.03 {
		t.Errorf("giantShare(3, 100) = %v, want 0.03", got)
	}
	if got := giantShare(1, 3); got != 0.3333 {
		t.Errorf("giantShare(1, 3) = %v, want 0.3333", got)
	}
}
