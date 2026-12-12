class Workflow {
    void Review(User user, Draft draft) {
        // The example PublishDraft(draft) is not a call.
        CheckDraft(user, draft);
        PublishDraft(draft);
    }
}
