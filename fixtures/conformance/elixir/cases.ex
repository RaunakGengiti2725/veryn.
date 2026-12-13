# Inert conformance input for static analysis only. Do not execute it.

defmodule Docflow.PublishingCases do
  import Docflow.Auth
  alias Docflow.Auth
  alias Docflow.Store

  def straight(user, doc) do
    require_publisher(user, doc)
    Store.publish(doc)
  end

  def both_arms(user, doc, urgent) do
    if urgent do
      require_publisher(user, doc)
    else
      require_publisher(user, doc)
    end
    Store.publish(doc)
  end

  def aliased(user, doc) do
    target = doc
    require_publisher(user, doc)
    Store.publish(target)
  end

  def stable_loop(user, doc, channels) do
    require_publisher(user, doc)
    Enum.each(channels, fn _channel ->
      Store.publish(doc)
    end)
  end

  def failure_exits(user, doc) do
    try do
      require_publisher(user, doc)
    rescue
      Auth.AccessDenied -> nil
    else
      _ -> Store.publish(doc)
    end
  end

  def imported_check(user, doc) do
    Auth.require_publisher(user, doc)
    Store.publish(doc)
  end

  def sql_key(user, doc, status) do
    require_publisher(user, doc)
    Store.DB.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, Map.get(doc, :id)])
  end

  def loader_equal(user, doc_id, status) do
    doc = Store.DB.load_document(doc_id)
    require_publisher(user, doc)
    Store.DB.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])
  end

  def wrong_resource(user, doc, draft) do
    require_publisher(user, draft)
    Store.publish(doc)
  end

  def wrong_principal(user, doc, reviewer) do
    require_publisher(reviewer, doc)
    Store.publish(doc)
  end

  def one_arm(user, doc, urgent) do
    if urgent do
      require_publisher(user, doc)
    end
    Store.publish(doc)
  end

  def rebound(user, doc, draft) do
    require_publisher(user, doc)
    doc = draft
    Store.publish(doc)
  end

  def loop_rebound(user, doc, queue) do
    require_publisher(user, doc)
    Enum.reduce(queue, doc, fn item, current ->
      Store.publish(current)
      item
    end)
  end

  def failure_swallowed(user, doc) do
    try do
      require_publisher(user, doc)
    rescue
      Auth.AccessDenied -> nil
    end
    Store.publish(doc)
  end

  def sql_wrong_key(user, doc, status, target_id) do
    require_publisher(user, doc)
    Store.DB.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, target_id])
  end

  def loader_other(user, doc_id, other_id, status) do
    doc = Store.DB.load_document(doc_id)
    other = Store.DB.load_document(other_id)
    require_publisher(user, doc)
    Store.DB.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, Map.get(other, :id)])
  end

  def dynamic_call(user, doc, kind) do
    apply(Auth, kind, [user, doc])
    Store.publish(doc)
  end

  def shadowed_check(user, doc, hooks) do
    require_publisher = Map.get(hooks, :lookup).(:publisher)
    require_publisher.(user, doc)
    Store.publish(doc)
  end

  def distinct_join(user, doc, draft, use_draft) do
    target =
      if use_draft do
        require_publisher(user, draft)
        draft
      else
        require_publisher(user, doc)
        doc
      end
    Store.publish(target)
  end

  def sql_nonliteral(user, doc, status, statement) do
    require_publisher(user, doc)
    Store.DB.execute(statement, [status, Map.get(doc, :id)])
  end
end
