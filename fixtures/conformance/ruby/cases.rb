# frozen_string_literal: true

# Inert conformance input for static analysis only. Do not execute it.

require "docflow/auth"
require "docflow/store"

module Docflow
  module PublishingCases
    include Auth

    def straight(user, doc)
      require_publisher(user, doc)
      Store.publish(doc)
    end

    def both_arms(user, doc, urgent)
      if urgent
        require_publisher(user, doc)
      else
        require_publisher(user, doc)
      end
      Store.publish(doc)
    end

    def aliased(user, doc)
      target = doc
      require_publisher(user, doc)
      Store.publish(target)
    end

    def stable_loop(user, doc, channels)
      require_publisher(user, doc)
      channels.each do |_channel|
        Store.publish(doc)
      end
    end

    def failure_exits(user, doc)
      begin
        require_publisher(user, doc)
      rescue Auth::AccessDenied
        return
      end
      Store.publish(doc)
    end

    def imported_check(user, doc)
      Docflow::Auth.require_publisher(user, doc)
      Store.publish(doc)
    end

    def sql_key(user, doc, status)
      require_publisher(user, doc)
      Store::DB.execute('UPDATE documents SET status = $1 WHERE id = $2', [status, doc.id])
    end

    def loader_equal(user, doc_id, status)
      doc = Store::DB.load_document(doc_id)
      require_publisher(user, doc)
      Store::DB.execute('UPDATE documents SET status = $1 WHERE id = $2', [status, doc_id])
    end

    def wrong_resource(user, doc, draft)
      require_publisher(user, draft)
      Store.publish(doc)
    end

    def wrong_principal(user, doc, reviewer)
      require_publisher(reviewer, doc)
      Store.publish(doc)
    end

    def one_arm(user, doc, urgent)
      require_publisher(user, doc) if urgent
      Store.publish(doc)
    end

    def rebound(user, doc, draft)
      require_publisher(user, doc)
      doc = draft
      Store.publish(doc)
    end

    def loop_rebound(user, doc, queue)
      require_publisher(user, doc)
      queue.each do |item|
        Store.publish(doc)
        doc = item
      end
    end

    def failure_swallowed(user, doc)
      begin
        require_publisher(user, doc)
      rescue Auth::AccessDenied
        nil
      end
      Store.publish(doc)
    end

    def sql_wrong_key(user, doc, status, target_id)
      require_publisher(user, doc)
      Store::DB.execute('UPDATE documents SET status = $1 WHERE id = $2', [status, target_id])
    end

    def loader_other(user, doc_id, other_id, status)
      doc = Store::DB.load_document(doc_id)
      other = Store::DB.load_document(other_id)
      require_publisher(user, doc)
      Store::DB.execute('UPDATE documents SET status = $1 WHERE id = $2', [status, other.id])
    end

    def dynamic_call(user, doc, kind)
      Auth.public_send(kind, user, doc)
      Store.publish(doc)
    end

    def shadowed_check(user, doc, hooks)
      require_publisher = hooks.lookup(:publisher)
      require_publisher.call(user, doc)
      Store.publish(doc)
    end

    def distinct_join(user, doc, draft, use_draft)
      target =
        if use_draft
          require_publisher(user, draft)
          draft
        else
          require_publisher(user, doc)
          doc
        end
      Store.publish(target)
    end

    def sql_nonliteral(user, doc, status, statement)
      require_publisher(user, doc)
      Store::DB.execute(statement, [status, doc.id])
    end
  end
end
