# Inert conformance input for static analysis only. Do not run it.
source docflow/auth.sh
source docflow/store.sh

function straight {
    local user="$1" doc="$2"
    if ! require_publisher "$user" "$doc"; then
        return 1
    fi
    publish "$doc"
}

function both_arms {
    local user="$1" doc="$2" urgent="$3"
    if (( urgent )); then
        if ! require_publisher "$user" "$doc"; then
            return 1
        fi
    else
        if ! require_publisher "$user" "$doc"; then
            return 1
        fi
    fi
    publish "$doc"
}

function alias {
    local user="$1" doc="$2"
    local target="$doc"
    if ! require_publisher "$user" "$doc"; then
        return 1
    fi
    publish "$target"
}

function stable_loop {
    local user="$1" doc="$2" channels="$3"
    if ! require_publisher "$user" "$doc"; then
        return 1
    fi
    for channel in $channels; do
        if ! publish "$doc"; then
            return 1
        fi
    done
    return 0
}

function failure_exits {
    local user="$1" doc="$2"
    require_publisher "$user" "$doc"
    local err=$?
    if (( err != 0 )); then
        return 0
    fi
    publish "$doc"
}

function imported_check {
    local user="$1" doc="$2"
    if ! require_publisher "$user" "$doc"; then
        return 1
    fi
    publish "$doc"
}

function sql_key {
    local user="$1" doc="$2" status="$3"
    if ! require_publisher "$user" "$doc"; then
        return 1
    fi
    execute 'UPDATE documents SET status = $1 WHERE id = $2' "$status" "$doc"
}

function loader_equal {
    local user="$1" doc_id="$2" status="$3"
    local doc
    if ! doc="$(load_document "$doc_id")"; then
        return 1
    fi
    if ! require_publisher "$user" "$doc"; then
        return 1
    fi
    execute 'UPDATE documents SET status = $1 WHERE id = $2' "$status" "$doc_id"
}

function wrong_resource {
    local user="$1" doc="$2" draft="$3"
    if ! require_publisher "$user" "$draft"; then
        return 1
    fi
    publish "$doc"
}

function wrong_principal {
    local user="$1" doc="$2" reviewer="$3"
    if ! require_publisher "$reviewer" "$doc"; then
        return 1
    fi
    publish "$doc"
}

function one_arm {
    local user="$1" doc="$2" urgent="$3"
    if (( urgent )); then
        if ! require_publisher "$user" "$doc"; then
            return 1
        fi
    fi
    publish "$doc"
}

function rebound {
    local user="$1" doc="$2" draft="$3"
    if ! require_publisher "$user" "$doc"; then
        return 1
    fi
    doc="$draft"
    publish "$doc"
}

function loop_rebound {
    local user="$1" doc="$2" queue="$3"
    if ! require_publisher "$user" "$doc"; then
        return 1
    fi
    for item in $queue; do
        if ! publish "$doc"; then
            return 1
        fi
        doc="$item"
    done
    return 0
}

function failure_swallowed {
    local user="$1" doc="$2"
    if ! require_publisher "$user" "$doc"; then
        # The failure is ignored and publishing continues.
        :
    fi
    publish "$doc"
}

function sql_wrong_key {
    local user="$1" doc="$2" status="$3" target_id="$4"
    if ! require_publisher "$user" "$doc"; then
        return 1
    fi
    execute 'UPDATE documents SET status = $1 WHERE id = $2' "$status" "$target_id"
}

function loader_other {
    local user="$1" doc_id="$2" other_id="$3" status="$4"
    local doc
    if ! doc="$(load_document "$doc_id")"; then
        return 1
    fi
    local other
    if ! other="$(load_document "$other_id")"; then
        return 1
    fi
    if ! require_publisher "$user" "$doc"; then
        return 1
    fi
    execute 'UPDATE documents SET status = $1 WHERE id = $2' "$status" "$other"
}

function dynamic_call {
    local user="$1" doc="$2" checks="$3" kind="$4"
    if ! "${checks[$kind]}" "$user" "$doc"; then
        return 1
    fi
    publish "$doc"
}

function shadowed_check {
    local user="$1" doc="$2" hooks="$3"
    local require_publisher="$(hooks_lookup "$hooks" "publisher")"
    if ! "$require_publisher" "$user" "$doc"; then
        return 1
    fi
    publish "$doc"
}

function distinct_join {
    local user="$1" doc="$2" draft="$3" use_draft="$4"
    local target
    if (( use_draft )); then
        if ! require_publisher "$user" "$draft"; then
            return 1
        fi
        target="$draft"
    else
        if ! require_publisher "$user" "$doc"; then
            return 1
        fi
        target="$doc"
    fi
    publish "$target"
}

function sql_nonliteral {
    local user="$1" doc="$2" status="$3" statement="$4"
    if ! require_publisher "$user" "$doc"; then
        return 1
    fi
    execute "$statement" "$status" "$doc"
}
