class Workflow {
    void review(User user, Draft draft) {
        // The example publishDraft(draft) is not a call.
        checkDraft(user, draft);
        publishDraft(draft);
    }
}
