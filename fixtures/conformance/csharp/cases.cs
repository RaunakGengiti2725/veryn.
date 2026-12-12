// Inert conformance input for static analysis only. Do not execute it.
using System;
using System.Collections.Generic;
using Docflow.Auth;
using Docflow.Store;
using static Docflow.Auth.Access;
using static Docflow.Store.Storage;
using PublishAccess = Docflow.Auth.Access;

namespace Docflow.Publishing;

internal static class PublishingCases
{
    internal static void Straight(User user, Document doc)
    {
        RequirePublisher(user, doc);
        Publish(doc);
    }

    internal static void BothArms(User user, Document doc, bool urgent)
    {
        if (urgent)
        {
            RequirePublisher(user, doc);
        }
        else
        {
            RequirePublisher(user, doc);
        }
        Publish(doc);
    }

    internal static void Alias(User user, Document doc)
    {
        Document target = doc;
        RequirePublisher(user, doc);
        Publish(target);
    }

    internal static void StableLoop(User user, Document doc, IEnumerable<string> channels)
    {
        RequirePublisher(user, doc);
        foreach (string channel in channels)
        {
            Publish(doc);
        }
    }

    internal static void FailureExits(User user, Document doc)
    {
        try
        {
            RequirePublisher(user, doc);
        }
        catch (AccessDeniedException)
        {
            return;
        }
        Publish(doc);
    }

    internal static void ImportedCheck(User user, Document doc)
    {
        PublishAccess.RequirePublisher(user, doc);
        Publish(doc);
    }

    internal static void SqlKey(User user, Document doc, string status)
    {
        RequirePublisher(user, doc);
        Db.Execute("UPDATE documents SET status = $1 WHERE id = $2", new object[] { status, doc.Id });
    }

    internal static void LoaderEqual(User user, string docId, string status)
    {
        Document doc = Db.LoadDocument(docId);
        RequirePublisher(user, doc);
        Db.Execute("UPDATE documents SET status = $1 WHERE id = $2", new object[] { status, docId });
    }

    internal static void WrongResource(User user, Document doc, Document draft)
    {
        RequirePublisher(user, draft);
        Publish(doc);
    }

    internal static void WrongPrincipal(User user, Document doc, User reviewer)
    {
        RequirePublisher(reviewer, doc);
        Publish(doc);
    }

    internal static void OneArm(User user, Document doc, bool urgent)
    {
        if (urgent)
        {
            RequirePublisher(user, doc);
        }
        Publish(doc);
    }

    internal static void Rebound(User user, Document doc, Document draft)
    {
        RequirePublisher(user, doc);
        doc = draft;
        Publish(doc);
    }

    internal static void LoopRebound(User user, Document doc, IEnumerable<Document> queue)
    {
        RequirePublisher(user, doc);
        foreach (Document item in queue)
        {
            Publish(doc);
            doc = item;
        }
    }

    internal static void FailureSwallowed(User user, Document doc)
    {
        try
        {
            RequirePublisher(user, doc);
        }
        catch (AccessDeniedException)
        {
            // The failure is ignored and publishing continues.
        }
        Publish(doc);
    }

    internal static void SqlWrongKey(User user, Document doc, string status, string targetId)
    {
        RequirePublisher(user, doc);
        Db.Execute("UPDATE documents SET status = $1 WHERE id = $2", new object[] { status, targetId });
    }

    internal static void LoaderOther(User user, string docId, string otherId, string status)
    {
        Document doc = Db.LoadDocument(docId);
        Document other = Db.LoadDocument(otherId);
        RequirePublisher(user, doc);
        Db.Execute("UPDATE documents SET status = $1 WHERE id = $2", new object[] { status, other.Id });
    }

    internal static void DynamicCall(User user, Document doc, IReadOnlyDictionary<string, Action<User, Document>> checks, string kind)
    {
        checks[kind](user, doc);
        Publish(doc);
    }

    internal static void ShadowedCheck(User user, Document doc, Hooks hooks)
    {
        Action<User, Document> RequirePublisher = hooks.Lookup("publisher");
        RequirePublisher(user, doc);
        Publish(doc);
    }

    internal static void DistinctJoin(User user, Document doc, Document draft, bool useDraft)
    {
        Document target;
        if (useDraft)
        {
            RequirePublisher(user, draft);
            target = draft;
        }
        else
        {
            RequirePublisher(user, doc);
            target = doc;
        }
        Publish(target);
    }

    internal static void SqlNonliteral(User user, Document doc, string status, string statement)
    {
        RequirePublisher(user, doc);
        Db.Execute(statement, new object[] { status, doc.Id });
    }
}
