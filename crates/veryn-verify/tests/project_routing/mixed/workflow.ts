function review(user: User, draft: Draft) {
  /* café */ editor.checkDraft(user, draft);
  editor.publishDraft(draft);
  // The example publishDraft(draft) is not a call.
}
