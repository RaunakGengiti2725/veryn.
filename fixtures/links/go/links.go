// 1 parameter GET; 2 POST; 3 wrong method; 4 wrong path; 5 ambiguous;
// 6 dynamic path; 7 dynamic method; 8 lookalike; 9 mounted router.
package links

import "net/http"

func register(show, create, form, list http.HandlerFunc) {
	// Both registration forms use the same Go 1.22 mux.
	mux := http.DefaultServeMux
	mux.HandleFunc("GET /docs/{id}", show)
	mux.HandleFunc("POST /docs", create)
	http.HandleFunc("GET /docs/new", form)

	sub := http.NewServeMux()
	sub.HandleFunc("GET /list", list)
	mux.Handle("/api/", http.StripPrefix("/api", sub))
}

func calls(url, method string, cache http.Header) {
	http.Get("http://svc.invalid/docs/42?view=full")
	http.NewRequest("POST", "http://svc.invalid/docs", nil)
	http.NewRequest("POST", "http://svc.invalid/docs/42", nil)
	http.Get("http://svc.invalid/Docs/42")
	http.Get("http://svc.invalid/docs/new")
	http.Get(url)
	http.NewRequest(method, "http://svc.invalid/docs", nil)
	cache.Get("/docs")
}
