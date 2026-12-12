// Inert conformance input for static analysis only. Do not execute it.
package publishing

import (
	"example.com/docflow/auth"
	access "example.com/docflow/auth"
	"example.com/docflow/store"
)

func Straight(user auth.User, doc *store.Document) error {
	if err := auth.RequirePublisher(user, doc); err != nil {
		return err
	}
	return store.Publish(doc)
}

func BothArms(user auth.User, doc *store.Document, urgent bool) error {
	if urgent {
		if err := auth.RequirePublisher(user, doc); err != nil {
			return err
		}
	} else {
		if err := auth.RequirePublisher(user, doc); err != nil {
			return err
		}
	}
	return store.Publish(doc)
}

func Alias(user auth.User, doc *store.Document) error {
	target := doc
	if err := auth.RequirePublisher(user, doc); err != nil {
		return err
	}
	return store.Publish(target)
}

func StableLoop(user auth.User, doc *store.Document, channels []string) error {
	if err := auth.RequirePublisher(user, doc); err != nil {
		return err
	}
	for range channels {
		if err := store.Publish(doc); err != nil {
			return err
		}
	}
	return nil
}

func FailureExits(user auth.User, doc *store.Document) error {
	err := auth.RequirePublisher(user, doc)
	if err != nil {
		return nil
	}
	return store.Publish(doc)
}

func ImportedCheck(user auth.User, doc *store.Document) error {
	if err := access.RequirePublisher(user, doc); err != nil {
		return err
	}
	return store.Publish(doc)
}

func SQLKey(user auth.User, doc *store.Document, status string) error {
	if err := auth.RequirePublisher(user, doc); err != nil {
		return err
	}
	return store.DB.Execute("UPDATE documents SET status = $1 WHERE id = $2", []any{status, doc.ID})
}

func LoaderEqual(user auth.User, docID string, status string) error {
	doc, err := store.DB.LoadDocument(docID)
	if err != nil {
		return err
	}
	if err := auth.RequirePublisher(user, doc); err != nil {
		return err
	}
	return store.DB.Execute("UPDATE documents SET status = $1 WHERE id = $2", []any{status, docID})
}

func WrongResource(user auth.User, doc *store.Document, draft *store.Document) error {
	if err := auth.RequirePublisher(user, draft); err != nil {
		return err
	}
	return store.Publish(doc)
}

func WrongPrincipal(user auth.User, doc *store.Document, reviewer auth.User) error {
	if err := auth.RequirePublisher(reviewer, doc); err != nil {
		return err
	}
	return store.Publish(doc)
}

func OneArm(user auth.User, doc *store.Document, urgent bool) error {
	if urgent {
		if err := auth.RequirePublisher(user, doc); err != nil {
			return err
		}
	}
	return store.Publish(doc)
}

func Rebound(user auth.User, doc *store.Document, draft *store.Document) error {
	if err := auth.RequirePublisher(user, doc); err != nil {
		return err
	}
	doc = draft
	return store.Publish(doc)
}

func LoopRebound(user auth.User, doc *store.Document, queue []*store.Document) error {
	if err := auth.RequirePublisher(user, doc); err != nil {
		return err
	}
	for _, item := range queue {
		if err := store.Publish(doc); err != nil {
			return err
		}
		doc = item
	}
	return nil
}

func FailureSwallowed(user auth.User, doc *store.Document) error {
	if err := auth.RequirePublisher(user, doc); err != nil {
		// The failure is ignored and publishing continues.
	}
	return store.Publish(doc)
}

func SQLWrongKey(user auth.User, doc *store.Document, status string, targetID string) error {
	if err := auth.RequirePublisher(user, doc); err != nil {
		return err
	}
	return store.DB.Execute("UPDATE documents SET status = $1 WHERE id = $2", []any{status, targetID})
}

func LoaderOther(user auth.User, docID string, otherID string, status string) error {
	doc, err := store.DB.LoadDocument(docID)
	if err != nil {
		return err
	}
	other, err := store.DB.LoadDocument(otherID)
	if err != nil {
		return err
	}
	if err := auth.RequirePublisher(user, doc); err != nil {
		return err
	}
	return store.DB.Execute("UPDATE documents SET status = $1 WHERE id = $2", []any{status, other.ID})
}

func DynamicCall(user auth.User, doc *store.Document, checks map[string]auth.Check, kind string) error {
	if err := checks[kind](user, doc); err != nil {
		return err
	}
	return store.Publish(doc)
}

func ShadowedCheck(user auth.User, doc *store.Document, hooks auth.Hooks) error {
	auth := hooks.Lookup("publisher")
	if err := auth.RequirePublisher(user, doc); err != nil {
		return err
	}
	return store.Publish(doc)
}

func DistinctJoin(user auth.User, doc *store.Document, draft *store.Document, useDraft bool) error {
	var target *store.Document
	if useDraft {
		if err := auth.RequirePublisher(user, draft); err != nil {
			return err
		}
		target = draft
	} else {
		if err := auth.RequirePublisher(user, doc); err != nil {
			return err
		}
		target = doc
	}
	return store.Publish(target)
}

func SQLNonliteral(user auth.User, doc *store.Document, status string, statement string) error {
	if err := auth.RequirePublisher(user, doc); err != nil {
		return err
	}
	return store.DB.Execute(statement, []any{status, doc.ID})
}
