package store

import "testing"

func TestComputeRatio(t *testing.T) {
	if r, s := computeRatio(50, 0); r != nil || s != 1 {
		t.Errorf("zero src: ratio=%v share=%v, want nil, 1", r, s)
	}
	if r, s := computeRatio(0, 0); r != nil || s != 0 {
		t.Errorf("both zero: ratio=%v share=%v, want nil, 0", r, s)
	}
	r, s := computeRatio(50, 100)
	if r == nil || *r != 0.5 || s != 0.3333 {
		t.Errorf("50/100: ratio=%v share=%v, want 0.5, 0.3333", r, s)
	}
}
