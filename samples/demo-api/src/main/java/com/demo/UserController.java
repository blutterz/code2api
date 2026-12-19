package com.demo;

import org.springframework.web.bind.annotation.DeleteMapping;
import org.springframework.web.bind.annotation.GetMapping;
import org.springframework.web.bind.annotation.PathVariable;
import org.springframework.web.bind.annotation.PostMapping;
import org.springframework.web.bind.annotation.RequestBody;
import org.springframework.web.bind.annotation.RequestMapping;
import org.springframework.web.bind.annotation.RestController;

/**
 * Users of the demo shop.
 */
@RestController
@RequestMapping(ApiPaths.BASE + "/users")
public class UserController {

    /** The list behind {@code GET /users}. */
    @GetMapping
    public String list() {
        return "[]";
    }

    @GetMapping("/{id:\\d+}")
    public String get(@PathVariable Long id) {
        return "{\"id\":" + id + "}";
    }

    /** Both spellings of create answer the same handler. */
    @PostMapping(value = {"", "/create"}, produces = "application/json")
    public String create(@RequestBody String body) {
        return body;
    }

    /**
     * What the load balancer asks.
     *
     * @ignore a probe, not an endpoint anyone documents
     */
    @GetMapping("/probe")
    public String probe() {
        return "ok";
    }

    @DeleteMapping("/{id}")
    public void delete(@PathVariable Long id) {
    }

    public String notAnEndpoint() {
        return "";
    }
}
