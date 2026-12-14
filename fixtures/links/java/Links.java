// 1 parameter GET; 2 POST; 3 wrong method; 4 wrong path; 5 ambiguous;
// 6 dynamic path; 7 dynamic method; 8 lookalike; 9 mounted router.
import java.util.Map;
import org.springframework.http.HttpMethod;
import org.springframework.web.bind.annotation.GetMapping;
import org.springframework.web.bind.annotation.RequestMapping;
import org.springframework.web.bind.annotation.RequestMethod;
import org.springframework.web.bind.annotation.RestController;
import org.springframework.web.client.RestTemplate;
import org.springframework.web.reactive.function.client.WebClient;

@RestController
class Docs {
    @GetMapping("/docs/{id}")
    void show() {}

    @RequestMapping(value = "/docs", method = RequestMethod.POST)
    void create() {}

    @GetMapping("/docs/new")
    void form() {}
}

@RestController
@RequestMapping("/api")
class Mounted {
    @GetMapping("/list")
    void list() {}
}

class Calls {
    void calls(String url, HttpMethod method, Map<String, String> cache) {
        RestTemplate rest = new RestTemplate();
        WebClient web = WebClient.create();
        rest.getForObject("http://svc.invalid/docs/42?view=full", String.class);
        rest.postForObject("http://svc.invalid/docs", null, String.class);
        rest.postForObject("http://svc.invalid/docs/42", null, String.class);
        web.get().uri("http://svc.invalid/Docs/42").retrieve();
        web.get().uri("http://svc.invalid/docs/new").retrieve();
        rest.getForObject(url, String.class);
        rest.exchange("http://svc.invalid/docs", method, null, String.class);
        cache.get("/docs");
    }
}
