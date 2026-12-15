"use strict";

var fs = require("fs");
var http = require("http");
var os = require("os");
var crypto = require("crypto");
var path = require("path");
var serviceId = require("./package.json").name;
var appId = serviceId.slice(0, -".setup".length);
var mime = { "index.html": "text/html; charset=utf-8", "form.js": "text/javascript", "form.css": "text/css", "icon.png": "image/png", "wordmark.svg": "image/svg+xml", "seal.js": "text/javascript", "seal_bg.wasm": "application/wasm" };
var current;

function privateAddress() {
    var network = os.networkInterfaces();
    var names = Object.keys(network).filter(function (name) {
        return !/^(lo|docker|tun|tap|veth|p2p|br-|vmnet)/i.test(name);
    });
    for (var i = 0; i < names.length; i++) {
        var entries = network[names[i]];
        for (var j = 0; j < entries.length; j++) {
            var entry = entries[j];
            if (!entry.internal && /^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.)/.test(entry.address)) {
                return entry.address;
            }
        }
    }
}

function allowed(message) {
    var ls = message.ls2Message;
    var id = ls && typeof ls.applicationID === "function" && ls.applicationID();
    var name = !id && ls && typeof ls.senderServiceName === "function" && ls.senderServiceName();
    var sender = id || name || message.sender || "";
    return typeof sender === "string" && (sender === appId ||
        (sender.indexOf(appId + (name ? "-" : " ")) === 0 && /^\d+$/.test(sender.slice(appId.length + 1))));
}

function expired(session) {
    // A transfer accepted just before the deadline must survive the next TV poll.
    return Date.now() >= session.until + (session.data ? 10000 : 0) || Date.now() - session.lastPoll > 15000;
}

function close(session) {
    if (session !== current) return;
    current = null;
    clearInterval(session.expiry);
    session.data = null;
    session.server.close();
}

function serve(session, req, res) {
    res.setHeader("Cache-Control", "no-store");
    res.setHeader("Content-Security-Policy", "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'");
    res.setHeader("Referrer-Policy", "no-referrer");
    res.setHeader("X-Content-Type-Options", "nosniff");
    res.setHeader("Connection", "close");
    function finish(code) {
        res.statusCode = code;
        res.end();
    }
    if (current !== session || !session.host || req.headers.host !== session.host ||
        req.url.indexOf(session.prefix) !== 0 || Date.now() >= session.until) return finish(404);
    var file = req.url.slice(session.prefix.length) || "index.html";
    if (req.method === "GET" && Object.prototype.hasOwnProperty.call(mime, file)) {
        res.setHeader("Content-Type", mime[file]);
        var stream = fs.createReadStream(path.join(__dirname, file));
        stream.on("error", function () { res.destroy(); });
        stream.pipe(res);
        return;
    }
    if (req.method !== "POST" || file !== "transfer" ||
        req.headers.origin !== "http://" + session.host ||
        req.headers["content-type"] !== "application/octet-stream") return finish(403);
    if (session.data) return finish(409);
    var body = "";
    req.setEncoding("utf8");
    req.on("error", function () { res.destroy(); });
    req.on("data", function (chunk) {
        if (body === null) return;
        if (body.length + chunk.length > 11000) {
            body = null;
            return finish(413);
        }
        body += chunk;
    });
    req.on("end", function () {
        if (body === null) return;
        if (!/^[\w-]{40,11000}$/.test(body)) return finish(400);
        if (current !== session || Date.now() >= session.until || session.data) return finish(409);
        session.data = body;
        finish(202);
    });
}

function install(service, address) {
    function command(method, run) {
        service.register(method, function (message) {
            var token = message.payload && message.payload.token;
            var sent = false;
            function respond(result) {
                if (sent) return;
                sent = true;
                try { message.respond(result || { returnValue: false }); } catch (_) {}
            }
            try {
                if (!allowed(message) || typeof token !== "string" || !/^[\w-]{32}$/.test(token)) return respond();
                run(token, respond);
            } catch (_) { respond(); }
        });
    }
    command("begin", function (token, respond) {
        var ip = address();
        if (!ip) return respond();
        if (current) close(current);
        var session = {
            token: token, prefix: "/" + crypto.randomBytes(16).toString("hex") + "/",
            until: Date.now() + 180000, lastPoll: Date.now(), data: null
        };
        current = session;
        var server = session.server = http.createServer(function (req, res) { serve(session, req, res); });
        server.maxConnections = 8;
        server.setTimeout(8000);
        server.on("error", function () { close(session); respond(); });
        session.expiry = setInterval(function () {
            if (expired(session)) close(session);
        }, 1000);
        server.listen(0, ip, function () {
            if (session !== current) return respond();
            session.host = ip + ":" + server.address().port;
            respond({ returnValue: true, url: "http://" + session.host + session.prefix });
        });
    });
    command("take", function (token, respond) {
        if (!current || current.token !== token || expired(current)) return respond();
        current.lastPoll = Date.now();
        var data = current.data;
        if (data) close(current);
        respond({ returnValue: true, data: data });
    });
    command("stop", function (token, respond) {
        if (current && current.token === token) close(current);
        respond({ returnValue: true });
    });
}

module.exports = function (service, address) {
    install(service, address || privateAddress);
};
