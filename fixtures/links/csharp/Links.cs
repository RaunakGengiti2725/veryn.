// 1 parameter GET; 2 POST; 3 wrong method; 4 wrong path; 5 ambiguous;
// 6 dynamic path; 7 dynamic method; 8 lookalike; 9 mounted router.
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Mvc;
using System.Net.Http;
using System.Threading.Tasks;

class Links
{
    static void Register(WebApplication app)
    {
        app.MapGet("/docs/{id}", Show);
        app.MapGet("/docs/new", Form);
        var group = app.MapGroup("/api");
        group.MapGet("/list", List);
    }

    static string Show(string id) => id;
    static string Form() => "";
    static string List() => "";

    static async Task Calls(string url, HttpMethod method, Cache cache)
    {
        using var http = new HttpClient();
        await http.GetAsync("http://svc.invalid/docs/42?view=full");
        await http.PostAsync("http://svc.invalid/docs", null);
        await http.PostAsync("http://svc.invalid/docs/42", null);
        await http.GetAsync("http://svc.invalid/Docs/42");
        await http.GetAsync("http://svc.invalid/docs/new");
        await http.GetAsync(url);
        await http.SendAsync(new HttpRequestMessage(method, "http://svc.invalid/docs"));
        await cache.GetAsync("/docs");
    }

    interface Cache { Task GetAsync(string key); }
}

public class DocsController : ControllerBase
{
    [HttpPost("/docs")]
    public void Create() {}
}
