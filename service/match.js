"use strict";

var crypto = require("crypto");
var files = {"index.html":"match.html", "match.css":"match.css", "match.js":"match-client.js", "wordmark.svg":"wordmark.svg"};

function create(input) {
    if (input.length > 20000) return;
    var cards = JSON.parse(input);
    if (!Array.isArray(cards) || !cards.length || cards.length > 12) return;
    if (!cards.every(function (card) {
        return Array.isArray(card) && card.length === 2 && card.every(function (value) {
            return typeof value === "string" && value.length <= 240 && !/https?:\/\//i.test(value);
        });
    })) return;
    return { cards: cards, seats: [], ticket: crypto.randomBytes(16).toString("hex") };
}

function errorPage(language, code) {
    var messages = {
        nl: ["Verbind je telefoon met de wifi van je tv en scan de QR-code opnieuw.", "Start een nieuwe ronde op je tv en scan de nieuwe QR-code."],
        en: ["Connect to the same Wi-Fi as your TV and scan the QR code again.", "Start another round on your TV and scan the new QR code."],
        de: ["Verbinde dich mit dem WLAN deines Fernsehers und scanne den QR-Code erneut.", "Starte eine neue Runde am Fernseher und scanne den neuen QR-Code."],
        fr: ["Connectez-vous au Wi-Fi du téléviseur et scannez à nouveau le code QR.", "Lancez une nouvelle partie sur le téléviseur et scannez le nouveau code QR."]
    };
    var lang = String(language || "").slice(0, 2).toLowerCase();
    if (!Object.prototype.hasOwnProperty.call(messages, lang)) lang = "en";
    return '<!doctype html><html lang="' + lang + '"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">' +
        '<title>SIERUS Match</title><h1>SIERUS Match</h1><p>' + messages[lang][code === 403 ? 0 : 1] + '</p></html>';
}

function status(room) {
    var matched = [], seats = room.seats;
    if (seats.length === 2) {
        room.cards.forEach(function (_, index) {
            if (seats[0].votes[index] === 1 && seats[1].votes[index] === 1) matched.push(index);
        });
    }
    return {
        matched: matched,
        counts: seats.map(function (seat) { return Object.keys(seat.votes).length; })
    };
}

function serve(room, req, res, session, file, valid) {
    function end(code, result) {
        res.statusCode = code;
        res.setHeader("Content-Type","application/json");
        res.end(result ? JSON.stringify(result) : "");
    }
    if (req.method !== "POST" || file !== "vote" || req.headers.origin !== "http://" + session.host ||
        req.headers["content-type"] !== "application/json") return end(403);
    var body = "";
    req.setEncoding("utf8");
    req.on("error", function () { res.destroy(); });
    req.on("data", function (chunk) {
        if (body === null) return;
        if (body.length + chunk.length > 128) {
            body = null;
            return end(413);
        }
        body += chunk;
    });
    req.on("end", function () {
        if (body === null) return;
        if (!valid()) return end(410);
        var action;
        try { action = JSON.parse(body); } catch (_) { return end(400); }
        if (!action || typeof action !== "object") return end(400);
        var cookie = /(?:^|; *)sierusSeat=([a-f0-9]{32})(?:;|$)/.exec(req.headers.cookie || "");
        var seat = room.seats.filter(function (s) { return cookie && s.id === cookie[1]; })[0];
        if (!seat) {
            if (action.type !== "join" || action.ticket !== room.ticket) return end(403);
            if (room.seats.length >= 2) return end(409);
            seat = {id:crypto.randomBytes(16).toString("hex"),votes:{}};
            room.seats.push(seat);
            res.setHeader("Set-Cookie", "sierusSeat=" + seat.id + "; Path=" + session.prefix + "; Max-Age=600; HttpOnly; SameSite=Strict");
        }
        if (action.type === "rate") {
            var n = action.index;
            if (typeof n !== "number" || n % 1 !== 0 || n < 0 || n >= room.cards.length ||
                (action.like !== true && action.like !== false)) return end(400);
            seat.votes[n] = action.like ? 1 : 0;
        } else if (action.type !== "join" && action.type !== "poll") return end(400);
        var reply = status(room);
        reply.mine = seat.votes;
        if (action.type === "join") reply.cards = room.cards;
        end(200,reply);
    });
}

module.exports = {
    create: create, serve: serve, status: status, errorPage: errorPage,
    file: function (name) { return Object.prototype.hasOwnProperty.call(files,name) && files[name]; }
};
