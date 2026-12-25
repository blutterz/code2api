package com.demo;

import org.springframework.web.bind.annotation.GetMapping;
import org.springframework.web.bind.annotation.PathVariable;
import org.springframework.web.bind.annotation.PostMapping;
import org.springframework.web.bind.annotation.RequestBody;
import org.springframework.web.bind.annotation.RequestMapping;
import org.springframework.web.bind.annotation.RequestParam;
import org.springframework.web.bind.annotation.RestController;
import org.springframework.web.server.ServerWebExchange;
import reactor.core.publisher.Flux;
import reactor.core.publisher.Mono;

/**
 * Reviews, served the reactive way: the same annotations, with the answer wrapped in a publisher.
 */
@RestController
@RequestMapping(ApiPaths.BASE + "/reviews")
public class ReviewController {

    /** One review, whenever the store gets around to answering. */
    @GetMapping("/{id}")
    public Mono<String> one(@PathVariable Long id, ServerWebExchange exchange) {
        return Mono.empty();
    }

    /** A stream, so the caller reads an array of what the handler names. */
    @GetMapping
    public Flux<String> list(@RequestParam String lang) {
        return Flux.empty();
    }

    /** The request arrives as a publisher too: the body is what sits inside it. */
    @PostMapping
    public Mono<String> add(@RequestBody Mono<String> body) {
        return body;
    }
}
