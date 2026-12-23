"use strict";
(function () {
    const words = {
        nl: ["Kies samen wat je kijkt. Jullie zien alleen de titels die jullie allebei liken.", "Meedoen", "Overslaan", "Leuk", "Vorige keuze", "Jullie matches", "Wachten op de tweede telefoon…", "Kies allebei je favorieten.", "Je bent klaar", "Kies op de tv een match.", "Nog geen match", "Kies opnieuw of start op de tv een andere ronde.", "Er doen al twee telefoons mee.", "Deze ronde is afgelopen. Scan de nieuwe code op de tv.", "Geen verbinding. Controleer je wifi.", "Opnieuw proberen"],
        en: ["Pick what to watch. You’ll only see the titles you both like.", "Join", "Skip", "Like", "Previous choice", "Your matches", "Waiting for the second phone…", "Pick your favorites.", "You’re done", "Choose a match on TV.", "No match yet", "Change a vote or start another round on TV.", "Two phones have already joined.", "This round has ended. Scan a new code on TV.", "Can’t connect. Check your Wi-Fi.", "Try again"],
        de: ["Wählt gemeinsam. Ihr seht nur die Titel, die euch beiden gefallen.", "Mitmachen", "Überspringen", "Gefällt mir", "Zurück", "Eure Treffer", "Warten auf das zweite Handy…", "Wählt eure Favoriten.", "Fertig", "Wählt einen Treffer am TV.", "Noch kein Treffer", "Ändert eure Wahl oder startet eine neue Runde am TV.", "Es nehmen bereits zwei Handys teil.", "Diese Runde ist vorbei. Scanne den neuen Code am TV.", "Keine Verbindung. Prüfe dein WLAN.", "Erneut versuchen"],
        fr: ["Choisissez ensemble. Seuls vos coups de cœur communs apparaîtront.", "Participer", "Passer", "J’aime", "Choix précédent", "Vos choix communs", "En attente du deuxième téléphone…", "Choisissez vos favoris.", "Terminé", "Sélectionnez un titre sur la télé.", "Aucun choix commun", "Modifiez un vote ou relancez une partie sur la télé.", "Deux téléphones participent déjà.", "La partie est terminée. Scannez le nouveau code sur la télé.", "Connexion impossible. Vérifiez le Wi-Fi.", "Réessayer"]
    };
    const lang = navigator.language.split("-")[0];
    const t = words[lang] || words.en;
    document.documentElement.lang = words[lang] ? lang : "en";
    const node = id => document.getElementById(id);
    const text = (id, value) => { node(id).textContent = value; };
    let cards, cursor = 0, busy = false, timer, joined = false, previous = "";
    text("status", t[0]); text("join", t[1]); text("pass", t[2]);
    node("like").querySelector("span").textContent = t[3];
    text("again", t[4]); text("heading", t[5]); text("retry", t[15]);
    function display(data) {
        const done = cursor >= cards.length;
        const finished = data.counts.length === 2 && data.counts.every(n => n === cards.length);
        const misses = !data.matched.length && finished;
        text("status", data.counts.length < 2 ? t[6] : finished && done ? (misses ? t[11] : t[9]) : t[7]);
        text("number", Math.min(cursor + 1, cards.length) + " / " + cards.length);
        text("title", done ? (misses ? t[10] : t[8]) : cards[cursor][0]);
        text("info", done ? (data.matched.length ? t[9] : "") : cards[cursor][1]);
        node("choices").hidden = done;
        node("again").hidden = !cursor;
        node("heading").hidden = !data.matched.length;
        const matches = data.matched.join(",");
        if (previous !== matches) {
            previous = matches;
            text("results", "");
            data.matched.forEach(i => {
                const li = document.createElement("li");
                li.textContent = cards[i][0];
                node("results").appendChild(li);
            });
        }
    }
    let ticket = location.hash.slice(1);
    let latest, queued;
    async function send(action) {
        if (busy) {
            if (busy === "poll" && action.type === "rate" && !queued) queued = action;
            return;
        }
        clearTimeout(timer);
        busy = action.type;
        const controller = new AbortController();
        const timeout = setTimeout(() => controller.abort(), 6500);
        try {
            const response = await fetch("vote", {
                method:"POST", headers:{"Content-Type":"application/json"},
                body:JSON.stringify(action), signal:controller.signal
            });
            node("retry").hidden = true;
            node("join").hidden = true;
            if (!response.ok) {
                node("deck").hidden = true;
                text("status", response.status === 409 ? t[12] : t[13]);
                return;
            }
            latest = await response.json();
            if (latest.cards) {
                if (ticket) history.replaceState(null, "", location.pathname);
                ticket = "";
                cards = latest.cards;
                cursor = Object.keys(latest.mine).length;
                joined = true;
            }
            if (action.type === "rate") cursor++;
            node("deck").hidden = false;
            display(latest);
            if (!document.hidden) timer = setTimeout(() => send({type:"poll"}), 1700);
        } catch (_) {
            text("status",t[14]);
            node("deck").hidden = node("join").hidden = true;
            node("retry").hidden = false;
        } finally {
            busy = false;
            clearTimeout(timeout);
            const next = queued;
            queued = null;
            if (next && !node("deck").hidden) send(next);
        }
    }
    node("join").onclick = node("retry").onclick = () => send({type:"join",ticket});
    node("like").onclick = () => send({type:"rate",index:cursor,like:true});
    node("pass").onclick = () => send({type:"rate",index:cursor,like:false});
    node("again").onclick = () => {
        if (cursor && !queued && (!busy || busy === "poll")) {
            cursor--;
            display(latest);
        }
    };
    document.addEventListener("visibilitychange", () => {
        clearTimeout(timer);
        if (!document.hidden && joined) send({type:"poll"});
    });
})();
