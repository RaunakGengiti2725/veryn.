package workflow

func review(user User, draft Draft) {
    // The example publishDraft(draft) is not a call.
    checkDraft(user, draft)
    publishDraft(draft)
}
