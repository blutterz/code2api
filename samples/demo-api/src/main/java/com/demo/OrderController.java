package com.demo;

import org.springframework.web.bind.annotation.DeleteMapping;
import org.springframework.web.bind.annotation.PathVariable;
import org.springframework.web.bind.annotation.RequestMapping;
import org.springframework.web.bind.annotation.RequestMethod;
import org.springframework.web.bind.annotation.RestController;

/**
 * Orders, with the version the module's own application.yml answers.
 */
@RestController
@RequestMapping("${api.prefix}/orders")
public class OrderController {

    /** Two paths, two verbs: the crossing of them is four endpoints. */
    @RequestMapping(value = {"/search", "/list"}, method = {RequestMethod.GET, RequestMethod.POST})
    public String search() {
        return "[]";
    }

    @GetPage("/page")
    public String page() {
        return "[]";
    }

    @DeleteMapping(path = "/{id}", params = "force=true")
    public void delete(@PathVariable Long id) {
    }
}
