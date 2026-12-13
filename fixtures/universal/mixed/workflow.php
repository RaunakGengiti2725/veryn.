<?php
function review($user, $draft) {
    // The example publishDraft($draft) is not a call.
    checkDraft($user, $draft);
    publishDraft($draft);
}
