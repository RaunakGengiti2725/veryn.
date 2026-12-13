-- Inert conformance input for static analysis only. Do not execute it.
local auth = require("docflow.auth")
local access = require("docflow.auth")
local store = require("docflow.store")

local M = {}

function M.straight(user, doc)
    if not auth.require_publisher(user, doc) then
        return false
    end
    return store.publish(doc)
end

function M.both_arms(user, doc, urgent)
    if urgent then
        if not auth.require_publisher(user, doc) then
            return false
        end
    else
        if not auth.require_publisher(user, doc) then
            return false
        end
    end
    return store.publish(doc)
end

function M.alias(user, doc)
    local target = doc
    if not auth.require_publisher(user, doc) then
        return false
    end
    return store.publish(target)
end

function M.stable_loop(user, doc, channels)
    if not auth.require_publisher(user, doc) then
        return false
    end
    for _, channel in ipairs(channels) do
        if not store.publish(doc) then
            return false
        end
    end
    return true
end

function M.failure_exits(user, doc)
    local ok = auth.require_publisher(user, doc)
    if not ok then
        return true
    end
    return store.publish(doc)
end

function M.imported_check(user, doc)
    if not access.require_publisher(user, doc) then
        return false
    end
    return store.publish(doc)
end

function M.sql_key(user, doc, status)
    if not auth.require_publisher(user, doc) then
        return false
    end
    return store.db.execute("UPDATE documents SET status = $1 WHERE id = $2", {status, doc.id})
end

function M.loader_equal(user, doc_id, status)
    local doc = store.db.load_document(doc_id)
    if doc == nil then
        return false
    end
    if not auth.require_publisher(user, doc) then
        return false
    end
    return store.db.execute("UPDATE documents SET status = $1 WHERE id = $2", {status, doc_id})
end

function M.wrong_resource(user, doc, draft)
    if not auth.require_publisher(user, draft) then
        return false
    end
    return store.publish(doc)
end

function M.wrong_principal(user, doc, reviewer)
    if not auth.require_publisher(reviewer, doc) then
        return false
    end
    return store.publish(doc)
end

function M.one_arm(user, doc, urgent)
    if urgent then
        if not auth.require_publisher(user, doc) then
            return false
        end
    end
    return store.publish(doc)
end

function M.rebound(user, doc, draft)
    if not auth.require_publisher(user, doc) then
        return false
    end
    doc = draft
    return store.publish(doc)
end

function M.loop_rebound(user, doc, queue)
    if not auth.require_publisher(user, doc) then
        return false
    end
    for _, item in ipairs(queue) do
        if not store.publish(doc) then
            return false
        end
        doc = item
    end
    return true
end

function M.failure_swallowed(user, doc)
    if not auth.require_publisher(user, doc) then
        -- The failure is ignored and publishing continues.
    end
    return store.publish(doc)
end

function M.sql_wrong_key(user, doc, status, target_id)
    if not auth.require_publisher(user, doc) then
        return false
    end
    return store.db.execute("UPDATE documents SET status = $1 WHERE id = $2", {status, target_id})
end

function M.loader_other(user, doc_id, other_id, status)
    local doc = store.db.load_document(doc_id)
    if doc == nil then
        return false
    end
    local other = store.db.load_document(other_id)
    if other == nil then
        return false
    end
    if not auth.require_publisher(user, doc) then
        return false
    end
    return store.db.execute("UPDATE documents SET status = $1 WHERE id = $2", {status, other.id})
end

function M.dynamic_call(user, doc, checks, kind)
    if not checks[kind](user, doc) then
        return false
    end
    return store.publish(doc)
end

function M.shadowed_check(user, doc, hooks)
    local auth = hooks.lookup("publisher")
    if not auth.require_publisher(user, doc) then
        return false
    end
    return store.publish(doc)
end

function M.distinct_join(user, doc, draft, use_draft)
    local target
    if use_draft then
        if not auth.require_publisher(user, draft) then
            return false
        end
        target = draft
    else
        if not auth.require_publisher(user, doc) then
            return false
        end
        target = doc
    end
    return store.publish(target)
end

function M.sql_nonliteral(user, doc, status, statement)
    if not auth.require_publisher(user, doc) then
        return false
    end
    return store.db.execute(statement, {status, doc.id})
end

return M
