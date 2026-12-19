package com.demo

import org.springframework.web.bind.annotation.GetMapping
import org.springframework.web.bind.annotation.PathVariable
import org.springframework.web.bind.annotation.RequestMapping
import org.springframework.web.bind.annotation.RequestParam
import org.springframework.web.bind.annotation.RestController

/** A catalogue, written the way Kotlin teams write it. */
const val PRODUCTS = "/products"

@RestController
@RequestMapping(ApiPaths.BASE)
class ProductController {

    companion object {
        const val BY_ID = "/{id}"
    }

    @GetMapping(PRODUCTS + BY_ID)
    fun get(@PathVariable id: Long): String = "/products/" + id

    /** Search keeps its path in a template hole. */
    @GetMapping("\${PRODUCTS}/search")
    suspend fun search(@RequestParam q: String): String = "[]"
}
