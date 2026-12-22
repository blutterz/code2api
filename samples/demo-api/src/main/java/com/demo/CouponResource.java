package com.demo;

import jakarta.ws.rs.Consumes;
import jakarta.ws.rs.GET;
import jakarta.ws.rs.POST;
import jakarta.ws.rs.Path;
import jakarta.ws.rs.PathParam;
import jakarta.ws.rs.Produces;
import jakarta.ws.rs.QueryParam;
import jakarta.ws.rs.core.Context;
import jakarta.ws.rs.core.MediaType;
import jakarta.ws.rs.core.UriInfo;

/**
 * Coupons, the same shop written the JAX-RS way: the verb is its own annotation, and the path the
 * class's plus the method's.
 */
@Path(ApiPaths.BASE + "/coupons")
@Produces(MediaType.APPLICATION_JSON)
public class CouponResource {

    /** Which coupons a customer may still use. */
    @GET
    @Path("{id}")
    public String one(@PathParam("id") Long id, @QueryParam("channel") String channel, @Context UriInfo info) {
        return "{}";
    }

    @POST
    @Consumes(MediaType.APPLICATION_FORM_URLENCODED)
    public String add(String body) {
        return "{}";
    }
}
