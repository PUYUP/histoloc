package server

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"os"

	"histoloc/api/internal/store"
)

// savedContributors also keeps the identity keys, which are never part of an answer.
type savedContributors struct {
	Contributors *store.Contributors
	Keys         []string
}

func encodeResult(v any) (typ string, body []byte, err error) {
	switch x := v.(type) {
	case *store.Contributors:
		typ, v = "contributors", savedContributors{x, x.Keys()}
	case *store.ChurnSeries:
		typ = "churn"
	case *store.Timeline:
		typ = "timeline"
	case *store.AIReport:
		typ = "ai"
	case *store.RiskReport:
		typ = "risk"
	case *store.LifeReport:
		typ = "life"
	case *store.LanguageReport:
		typ = "languages"
	case *store.Survivors:
		typ = "survivors"
	case []store.ActivityBucket:
		typ = "activity"
	case []store.Hotspot:
		typ = "hotspots"
	default:
		return "", nil, fmt.Errorf("no way to save a %T", v)
	}
	body, err = json.Marshal(v)
	return
}

func decodeResult(typ string, body []byte) (any, error) {
	switch typ {
	case "contributors":
		var x savedContributors
		if err := json.Unmarshal(body, &x); err != nil {
			return nil, err
		}
		if x.Contributors == nil {
			return nil, fmt.Errorf("empty result")
		}
		return x.Contributors, x.Contributors.SetKeys(x.Keys)
	case "churn":
		x := new(store.ChurnSeries)
		return x, json.Unmarshal(body, x)
	case "languages":
		x := new(store.LanguageReport)
		return x, json.Unmarshal(body, x)
	case "survivors":
		x := new(store.Survivors)
		return x, json.Unmarshal(body, x)
	case "life":
		x := new(store.LifeReport)
		return x, json.Unmarshal(body, x)
	case "risk":
		x := new(store.RiskReport)
		return x, json.Unmarshal(body, x)
	case "ai":
		x := new(store.AIReport)
		return x, json.Unmarshal(body, x)
	case "timeline":
		x := new(store.Timeline)
		return x, json.Unmarshal(body, x)
	case "activity":
		var x []store.ActivityBucket
		err := json.Unmarshal(body, &x)
		return x, err
	case "hotspots":
		var x []store.Hotspot
		err := json.Unmarshal(body, &x)
		return x, err
	}
	return nil, fmt.Errorf("unknown result type %q", typ)
}

// buildID changes with every build, so results of an older program are served once but replaced.
func buildID() string {
	p, err := os.Executable()
	if err != nil {
		return "unknown"
	}
	f, err := os.Open(p)
	if err != nil {
		return "unknown"
	}
	defer f.Close()
	h := sha256.New()
	if _, err := io.Copy(h, f); err != nil {
		return "unknown"
	}
	return hex.EncodeToString(h.Sum(nil)[:12])
}
