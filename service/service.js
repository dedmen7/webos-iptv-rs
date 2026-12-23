"use strict";

var fs = require("fs");
var match = require("./match");
var http = require("http");
var os = require("os");
var crypto = require("crypto");
var path = require("path");
var serviceId = require("./package.json").name;
var appId = serviceId.slice(0, -".setup".length);
var mime = { "index.html": "text/html; charset=utf-8", "form.js": "text/javascript", "form.css": "text/css", "icon.png": "image/png", "wordmark.svg": "image/svg+xml", "seal.js": "text/javascript", "seal_bg.wasm": "application/wasm" };
var current;
var sessionWindow = 180000;
var chunkSize = 24576;
var maxBackup = 2 * 1024 * 1024;

var privateIp = /^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.)/;
var publicKey = /^[\w-]{43}$/;

function privatePeer(remote) {
    if (typeof remote !== "string" || !privateIp.test(remote)) return false;
    var parts = remote.split(".");
    return parts.length === 4 && parts.every(function (n) {
        return /^(0|[1-9]\d{0,2})$/.test(n) && Number(n) <= 255;
    });
}

function localPeer(ip, remote, network) {
    if (ip === "127.0.0.1") return remote === ip;
    if (!privatePeer(remote) || remote === ip) return false;
    var parts = remote.split(".");
    network = network || os.networkInterfaces();
    var own = ip.split(".");
    return Object.keys(network).some(function (name) {
        return network[name].some(function (entry) {
            if (entry.address !== ip) return false;
            var mask = (entry.netmask || "255.255.255.0").split(".");
            return own.every(function (n, i) { return ((n ^ parts[i]) & mask[i]) === 0; });
        });
    });
}

function destination(session, ticket) {
    var fields = /^SIERUS-TV1 http:\/\/([\d.]+):([1-9]\d{3,4})(\/[a-f0-9]{32}\/) ([\w-]{43})$/.exec(ticket);
    if (!fields || Number(fields[2]) < 1024 || Number(fields[2]) > 65535) return;
    if (!localPeer(session.ip, fields[1]) || fields[1] + ":" + fields[2] === session.host) return null;
    return { ip: fields[1], port: Number(fields[2]), prefix: fields[3], key: fields[4] };
}

function privateAddress() {
    var network = os.networkInterfaces();
    var names = Object.keys(network).filter(function (name) {
        return !/^(lo|docker|tun|tap|veth|p2p|br-|vmnet)/i.test(name);
    });
    for (var i = 0; i < names.length; i++) {
        var entries = network[names[i]];
        for (var j = 0; j < entries.length; j++) {
            var entry = entries[j];
            if (!entry.internal && privateIp.test(entry.address)) {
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
    var grace = session.outgoing || (session.data && session.mode !== "send" && session.mode !== "export");
    return Date.now() >= session.until + (grace ? 10000 : 0) || Date.now() - session.lastPoll > 15000;
}

function close(session) {
    if (session !== current) return;
    current = null;
    clearInterval(session.expiry);
    session.data = null;
    if (session.outgoing) session.outgoing.abort();
    session.server.close();
}

function forward(session, action, body, respond) {
    var peer = session.peer;
    var done = false;
    var request = session.outgoing = http.request({
        host: peer.ip, port: peer.port, localAddress: session.ip, method: "POST",
        path: peer.prefix + action, agent: false,
        headers: { "Content-Type": "application/octet-stream", "Content-Length": Buffer.byteLength(body), Connection: "close" }
    });
    function finish(ok) {
        if (done) return;
        done = true;
        clearTimeout(timeout);
        session.outgoing = null;
        if (!ok || session !== current) {
            close(session);
            return respond();
        }
        if (action === "offer") {
            session.offered = true;
            session.until = Date.now() + sessionWindow;
        } else close(session);
        respond({ returnValue: true });
    }
    var timeout = setTimeout(function () { request.abort(); finish(false); }, 4500);
    request.on("error", function () { finish(false); });
    request.on("response", function (reply) {
        var accepted = reply.statusCode === 202;
        reply.destroy();
        finish(accepted);
    });
    request.end(body);
}

function serve(session, req, res) {
    res.setHeader("Cache-Control", "no-store");
    res.setHeader("Content-Security-Policy", "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'");
    res.setHeader("Referrer-Policy", "no-referrer");
    res.setHeader("X-Content-Type-Options", "nosniff");
    res.setHeader("Connection", "close");
    var matchPage = session.room && (req.method === "GET" || req.method === "HEAD");
    function finish(code) {
        res.statusCode = code;
        if (!matchPage) return res.end();
        res.setHeader("Content-Type", mime["index.html"]);
        res.setHeader("Content-Disposition", "inline");
        res.end(req.method === "HEAD" ? "" : match.errorPage(req.headers["accept-language"], code));
    }
    if (current !== session || !session.host || req.headers.host !== session.host ||
        req.url.indexOf(session.prefix) !== 0 || Date.now() >= session.until) return finish(404);
    if (session.mode === "send" && req.method === "GET" && session.peer) return finish(404);
    var file = req.url.slice(session.prefix.length) || "index.html";
    var type = Object.prototype.hasOwnProperty.call(mime, file) && mime[file];
    if (session.room) {
        // A routed phone still needs the QR fragment to claim a seat. Transfers stay subnet-only.
        var peer = req.socket.remoteAddress;
        var loopback = session.ip === "127.0.0.1" && peer === session.ip;
        if (expired(session) || (!loopback && (!privatePeer(peer) || peer === session.ip))) return finish(403);
        if (!matchPage) {
            return match.serve(session.room, req, res, session, file, function () {
                return current === session && !expired(session);
            });
        }
        file = match.file(file);
        if (!file) return finish(404);
        type = file === "match.css" ? "text/css" : file === "match-client.js" ? "text/javascript" : mime[file === "match.html" ? "index.html" : file];
    }
    if (session.mode !== "receive" && (req.method === "GET" || matchPage) && type) {
        res.setHeader("Content-Type", type);
        if (matchPage && file === "match.html") res.setHeader("Content-Disposition", "inline");
        if (req.method === "HEAD") return res.end();
        var stream = fs.createReadStream(path.join(__dirname, file));
        stream.on("error", function () { res.destroy(); });
        stream.pipe(res);
        return;
    }
    if (session.mode === "export" && req.method === "GET" && file === "backup.sierus" && session.ready) {
        res.setHeader("Content-Disposition", 'attachment; filename="sierus.sierus"');
        res.setHeader("Content-Type", "application/octet-stream");
        res.end(session.data);
        return;
    }
    if (req.method !== "POST" || req.headers["content-type"] !== "application/octet-stream") return finish(403);
    var limit;
    var remote = req.socket.remoteAddress;
    if (session.mode === "receive") {
        if (req.headers.origin !== undefined || !localPeer(session.ip, remote)) return finish(403);
        if (file === "offer" && !session.sender) limit = 43;
        else if (file === "copy" && session.sender === remote) limit = maxBackup;
        else return finish(409);
    } else {
        if (session.mode === "export" || file !== "transfer" ||
            req.headers.origin !== "http://" + session.host) return finish(403);
        if (session.peer) return finish(409);
        limit = session.mode === "send" ? 160 : session.mode === "import" ? maxBackup : 11000;
    }
    if (session.data || session.receiving) return finish(409);
    session.receiving = true;
    res.on("close", function () { session.receiving = false; });
    res.on("finish", function () { session.receiving = false; });
    var body = "";
    req.setEncoding("utf8");
    req.on("error", function () { res.destroy(); });
    req.on("data", function (chunk) {
        if (body === null) return;
        if (body.length + chunk.length > limit) {
            body = null;
            return finish(413);
        }
        body += chunk;
    });
    req.on("end", function () {
        if (body === null) return;
        if (current !== session || Date.now() >= session.until || session.data) return finish(409);
        if (session.mode === "send") {
            var peer = destination(session, body);
            if (peer === null) return finish(422);
            if (!peer) return finish(400);
            session.until = Date.now() + sessionWindow;
            session.peer = peer;
            session.pendingKey = peer.key;
        } else if (file === "offer") {
            if (!publicKey.test(body)) return finish(400);
            session.until = Date.now() + sessionWindow;
            session.sender = remote;
            session.pendingKey = body;
        } else {
            if (body.length < 40 || /[^\w-]/.test(body) ||
                ((session.mode === "import" || file === "copy") && body.indexOf("SIERUS1_") !== 0)) return finish(400);
            session.data = body;
        }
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
                run(token, respond, message.payload.data);
            } catch (_) { respond(); }
        });
    }
    command("begin", function (token, respond, mode) {
        var room;
        if (typeof mode === "string" && mode.slice(0, 6) === "match:") {
            room = match.create(mode.slice(6));
            if (!room) return respond();
            mode = "match";
        }
        if (!room && mode && mode !== "import" && mode !== "export" && mode !== "send" && mode !== "receive") return respond();
        var ip = address();
        if (!ip) return respond();
        if (current) close(current);
        var session = {
            token: token, ip: ip, prefix: "/" + crypto.randomBytes(16).toString("hex") + "/",
            room: room, until: Date.now() + (room ? 600000 : sessionWindow), lastPoll: Date.now(), data: null, mode: mode, position: 0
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
            var landing = room ? "index.html#" + room.ticket : "";
            respond({ returnValue: true, url: "http://" + session.host + session.prefix + landing });
        });
    });
    command("pair", function (token, respond, key) {
        if (!current || current.token !== token || expired(current) || current.mode !== "send" ||
            !current.peer || current.pendingKey || current.offered || current.outgoing ||
            typeof key !== "string" || !publicKey.test(key)) return respond();
        forward(current, "offer", key, respond);
    });
    command("append", function (token, respond, part) {
        if (!current || current.token !== token || expired(current) ||
            (current.mode !== "export" && !current.offered) ||
            current.ready || typeof part !== "string" || part.length > chunkSize || /[^\w-]/.test(part)) return respond();
        var data = current.data || "";
        if (data.length + part.length > maxBackup || (!data && part.indexOf("SIERUS1_") !== 0)) return respond();
        current.data = data + part;
        current.ready = part === "";
        current.lastPoll = Date.now();
        if (current.mode === "send" && current.ready) return forward(current, "copy", current.data, respond);
        respond({returnValue: true});
    });
    command("take", function (token, respond) {
        if (!current || current.token !== token || expired(current)) return respond();
        current.lastPoll = Date.now();
        if (current.room) return respond({ returnValue: true, data: JSON.stringify(match.status(current.room)) });
        if (current.pendingKey) {
            var peer = current.pendingKey;
            current.pendingKey = null;
            return respond({ returnValue: true, peer: peer });
        }
        if (current.mode === "export" || current.mode === "send") return respond({ returnValue: true });
        var data = current.data;
        if (!data) return respond({ returnValue: true });
        var piece = data.slice(current.position, current.position + chunkSize);
        current.position += piece.length;
        var more = current.position < data.length;
        if (!more) close(current);
        respond({ returnValue: true, data: piece, more: more });
    });
    command("stop", function (token, respond) {
        if (current && current.token === token) close(current);
        respond({ returnValue: true });
    });
}

module.exports = function (service, address) {
    install(service, address || privateAddress);
};
module.exports.localPeer = localPeer;
