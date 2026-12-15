"use strict";
(() => {
  const get = id => document.getElementById(id);
  const form = document.querySelector("form");
  const language = (navigator.language || "").split("-")[0];
  const index = Math.max(0, ["en", "nl", "de", "fr"].indexOf(language));
  document.documentElement.lang = ["en", "nl", "de", "fr"][index];
  const messages = {
    title: ["Connect your TV", "Koppel je tv", "TV verbinden", "Connectez votre TV"],
    description: ["Paste the link from your provider. Only use your trusted home network.", "Plak de link van je aanbieder. Gebruik alleen je vertrouwde thuisnetwerk.", "Füge den Link deines Anbieters ein. Verwende nur dein vertrauenswürdiges Heimnetz.", "Collez le lien de votre fournisseur. Utilisez uniquement votre réseau domestique de confiance."],
    link: ["M3U link", "M3U-link", "M3U-Link", "Lien M3U"],
    movies: ["Use this link as an Xtream account for movies and series too", "Gebruik deze link als Xtream-account voor films en series", "Diesen Link als Xtream-Konto für Filme und Serien nutzen", "Utiliser ce lien comme compte Xtream pour les films et séries"],
    host: ["Xtream server", "Xtream-server", "Xtream-Server", "Serveur Xtream"],
    user: ["Username", "Gebruikersnaam", "Benutzername", "Nom d’utilisateur"],
    pass: ["Password", "Wachtwoord", "Passwort", "Mot de passe"],
    extras: ["Name and TV guide (optional)", "Naam en tv-gids (optioneel)", "Name und TV-Programm (optional)", "Nom et guide TV (facultatif)"],
    label: ["Name", "Naam", "Name", "Nom"],
    epg: ["XMLTV link", "XMLTV-link", "XMLTV-Link", "Lien XMLTV"],
    submit: ["Send to TV", "Naar tv sturen", "An TV senden", "Envoyer à la TV"],
    expired: ["Scan a new QR code on the TV.", "Scan een nieuwe QR-code op je tv.", "Scanne einen neuen QR-Code auf dem TV.", "Scannez un nouveau code QR sur la TV."],
    invalid: ["Check the links and account details.", "Controleer je links en inloggegevens.", "Prüfe die Links und Zugangsdaten.", "Vérifiez les liens et les identifiants."],
    sent: ["Sent to TV", "Naar tv gestuurd", "An TV gesendet", "Envoyé à la TV"],
    confirm: ["Check the provider and confirm on your TV.", "Controleer de aanbieder en bevestig op je tv.", "Prüfe den Anbieter und bestätige auf dem TV.", "Vérifiez le fournisseur et confirmez sur votre TV."]
  };
  const show = (id, message) => { get(id).textContent = messages[message][index]; };
  Object.keys(messages).forEach(id => { if (get(id)) show(id, id); });
  let secret = location.hash.slice(1);
  history.replaceState(null, "", location.pathname);
  const clear = () => {
    secret = "";
    form.reset();
    form.hidden = true;
  };
  const expire = () => {
    clear();
    show("notice", "expired");
  };
  addEventListener("pagehide", clear);
  if (!/^[\w-]{43}$/.test(secret) || typeof wasm_bindgen !== "function") return expire();
  function url(value) {
    try {
      if (/[\u0000-\u001f\u007f-\u009f]/.test(value)) return null;
      const parsed = new URL(value);
      if (["http:", "https:"].includes(parsed.protocol) && !parsed.username && !parsed.password) return parsed;
    } catch (_) {}
    return null;
  }
  function canConvert(link) {
    if (!link || !link.pathname.endsWith("/get.php")) return false;
    return ["username", "password"].every(key => {
      const values = link.searchParams.getAll(key);
      return values.length === 1 && values[0].trim();
    });
  }
  function detect() {
    get("convert").hidden = !canConvert(url(get("playlist").value));
    get("convert-choice").checked = false;
  }
  get("playlist").oninput = detect;
  let account = false;
  function switchMethod(xtream) {
    account = xtream;
    get("playlist-fields").hidden = get("playlist").disabled = account;
    get("account-fields").hidden = get("account-fields").disabled = !account;
    get("m3u").setAttribute("aria-pressed", String(!account));
    get("xtream").setAttribute("aria-pressed", String(account));
    get("notice").textContent = "";
  }
  get("xtream").onclick = () => switchMethod(true);
  get("m3u").onclick = () => switchMethod(false);
  form.onsubmit = async event => {
    event.preventDefault();
    if (get("submit").disabled) return;
    const value = id => get(id).value.trim();
    const source = { name: value("name"), guide: value("guide") };
    const address = value(account ? "server" : "playlist");
    const parsed = url(address);
    if (!parsed || (source.guide && !url(source.guide)) || /[\u0000-\u001f\u007f-\u009f]/.test(source.name) ||
        (account && (/[?#]/.test(address) || !value("username") || !value("password"))) ||
        (!account && get("convert-choice").checked && !canConvert(parsed))) return show("notice", "invalid");
    if (account) {
      Object.assign(source, { server: address, username: value("username"), password: value("password") });
    } else {
      source.playlist = address;
      source.convert = get("convert-choice").checked;
    }
    get("submit").disabled = true;
    try {
      const body = wasm_bindgen.seal(secret, JSON.stringify(source));
      if (!body) {
        get("submit").disabled = false;
        return show("notice", "invalid");
      }
      const response = await fetch("transfer", {
        method: "POST", headers: { "Content-Type": "application/octet-stream" },
        credentials: "omit", redirect: "error", body
      });
      if (response.status !== 202) return expire();
      clear();
      show("title", "sent");
      show("description", "confirm");
      get("notice").textContent = "";
    } catch (_) { expire(); }
  };
  wasm_bindgen({ module_or_path: "seal_bg.wasm" }).then(() => {
    if (!secret) return;
    form.hidden = false;
    get("submit").disabled = false;
  }).catch(expire);
})();
