// R5 A second registered GetDoc makes R1 ambiguous.
using Docs;
using Grpc.Core;
using Microsoft.AspNetCore.Builder;
using System.Threading.Tasks;

class Second : DocService.DocServiceBase
{
    public override Task<Reply> GetDoc(Request req, ServerCallContext ctx) => Task.FromResult(new Reply());
}

class Ambiguous
{
    void Register(WebApplication app)
    {
        app.MapGrpcService<Second>();
    }
}
