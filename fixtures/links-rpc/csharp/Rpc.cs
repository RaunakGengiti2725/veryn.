// R1 GetDoc, R2 ListDocs, R3 wrong method, R4 wrong service,
// R6 dynamic method (N/A), R7 unregistered implementation, R8 lookalike.
using Docs;
using Grpc.Core;
using Microsoft.AspNetCore.Builder;
using System.Threading.Tasks;

class DocImpl : DocService.DocServiceBase
{
    public override Task<Reply> GetDoc(Request req, ServerCallContext ctx) => Task.FromResult(new Reply());
    public override Task<Reply> ListDocs(Request req, ServerCallContext ctx) => Task.FromResult(new Reply());
}

class Unregistered : DocService.DocServiceBase
{
    public override Task<Reply> DeleteDoc(Request req, ServerCallContext ctx) => Task.FromResult(new Reply());
}

class Rpc
{
    interface Cache { Reply GetDoc(Request req); }

    void Register(WebApplication app)
    {
        app.MapGrpcService<DocImpl>();
    }

    async Task Calls(ChannelBase channel, Request req, Cache cache)
    {
        var client = new DocService.DocServiceClient(channel);
        var users = new UserService.UserServiceClient(channel);
        await client.GetDocAsync(req);
        client.ListDocs(req);
        client.DeleteDoc(req);
        users.GetDoc(req);
        cache.GetDoc(req);
    }
}
