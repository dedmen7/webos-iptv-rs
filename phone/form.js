"use strict";
(() => {
  const get = id => document.getElementById(id);
  const form = document.querySelector("form");
  const language = (navigator.language || "").split("-")[0];
  const index = Math.max(0, ["en", "nl", "de", "fr"].indexOf(language));
  document.documentElement.lang = ["en", "nl", "de", "fr"][index];
  const messages = {
    pair: ["Scan the second TV", "Scan de tweede tv", "Zweiten TV scannen", "Scannez la deuxième TV"],
    photo: ["Choose Receive on the new TV. Take a close-up of the entire QR code. The photo stays on this phone.", "Kies Ontvangen op de nieuwe tv. Fotografeer de hele QR-code van dichtbij. De foto blijft op deze telefoon.", "Wähle Empfangen auf dem neuen TV. Fotografiere den ganzen QR-Code aus der Nähe. Das Foto bleibt auf diesem Handy.", "Choisissez Recevoir sur la nouvelle TV. Photographiez le code QR entier de près. La photo reste sur ce téléphone."],
    camera: ["Take a photo of the QR code", "Foto van QR-code maken", "QR-Code fotografieren", "Photographier le code QR"],
    network: ["Connect both TVs to the same home network or transfer using a file.", "Verbind beide tv’s met hetzelfde thuisnetwerk of kies Via een bestand.", "Verbinde beide TVs mit demselben Heimnetz oder wähle Per Datei.", "Connectez les deux TV au même réseau domestique ou choisissez Par fichier."],
    retry: ["Take another photo of just the second QR code.", "Probeer opnieuw met alleen de tweede QR-code in beeld.", "Fotografiere nur den zweiten QR-Code noch einmal.", "Réessayez avec uniquement le deuxième code QR dans le cadre."],
    compare: ["Compare the codes", "Vergelijk de codes", "Codes vergleichen", "Comparez les codes"],
    approve: ["Only choose Send on the old TV if both TVs show the same code. Then confirm on the new TV.", "Kies op de oude tv alleen Versturen als beide tv’s dezelfde code tonen. Bevestig daarna op de nieuwe tv.", "Wähle Senden auf dem alten TV nur bei identischen Codes. Bestätige danach auf dem neuen TV.", "Sélectionnez Envoyer sur l’ancienne TV si les codes sont identiques. Confirmez ensuite sur la nouvelle TV."],
    export: ["Save backup", "Back-up bewaren", "Backup speichern", "Enregistrer la sauvegarde"],
    import: ["Restore backup", "Back-up terugzetten", "Backup wiederherstellen", "Restaurer la sauvegarde"],
    download: ["Download encrypted file", "Versleuteld bestand downloaden", "Verschlüsselte Datei herunterladen", "Télécharger le fichier chiffré"],
    choose: ["Select a .sierus file", "Kies een .sierus-bestand", "Eine .sierus-Datei wählen", "Choisissez un fichier .sierus"],
    separate: ["Keep the recovery code shown on the TV separate from this file.", "Bewaar de herstelcode op de tv apart van dit bestand.", "Bewahre den Code vom TV getrennt von der Datei auf.", "Conservez le code affiché à la TV séparément du fichier."],
    unlock: ["Only enter the recovery code on your own TV.", "Voer de herstelcode alleen op je eigen tv in.", "Gib den Code nur auf deinem eigenen TV ein.", "Saisissez le code uniquement sur votre TV."],
    invalidFile: ["Select a valid SIERUS backup.", "Kies een geldige SIERUS-back-up.", "Wähle ein gültiges SIERUS-Backup.", "Choisissez une sauvegarde SIERUS valide."],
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
  async function readPhoto(file) {
    if (file.size > 24 * 1024 * 1024) return;
    const url = URL.createObjectURL(file);
    try {
      const image = new Image();
      image.src = url;
      await image.decode();
      const scale = Math.min(1, 1280 / Math.max(image.naturalWidth, image.naturalHeight));
      const canvas = document.createElement("canvas");
      const width = canvas.width = Math.round(image.naturalWidth * scale);
      const height = canvas.height = Math.round(image.naturalHeight * scale);
      const context = canvas.getContext("2d");
      context.drawImage(image, 0, 0, width, height);
      const pixels = context.getImageData(0, 0, width, height).data;
      const gray = new Uint8Array(width * height);
      for (let i = 0; i < gray.length; i++) {
        const offset = i * 4;
        gray[i] = (pixels[offset] + 2 * pixels[offset + 1] + pixels[offset + 2]) >> 2;
      }
      return wasm_bindgen.read_pair(width, height, gray);
    } finally { URL.revokeObjectURL(url); }
  }
  async function transfer(body) {
    const response = await fetch("transfer", {
      method: "POST", headers: { "Content-Type": "application/octet-stream" },
      credentials: "omit", redirect: "error", body
    });
    return response.status;
  }
  if (secret === "pair" && typeof wasm_bindgen === "function") {
    show("title", "pair");
    show("description", "photo");
    const button = get("pair-photo");
    const field = get("pair-camera");
    wasm_bindgen({ module_or_path: "seal_bg.wasm" }).then(() => { button.hidden = false; }).catch(expire);
    field.onchange = async () => {
      const file = field.files[0];
      field.value = "";
      if (!file || field.disabled) return;
      field.disabled = true;
      button.setAttribute("aria-busy", "true");
      get("notice").textContent = "";
      const ticket = await readPhoto(file).catch(() => null);
      const valid = /^SIERUS-TV1 http:\/\/[\d.]+:\d{4,5}\/[a-f0-9]{32}\/ [\w-]{43}$/.test(ticket);
      const status = valid ? await transfer(ticket).catch(() => 0) : 400;
      button.removeAttribute("aria-busy");
      if (status === 400 || status === 422) {
        field.disabled = false;
        return show("notice", status === 422 ? "network" : "retry");
      }
      button.hidden = true;
      if (status !== 202) return expire();
      show("title", "compare");
      show("description", "approve");
    };
    return;
  }
  if (secret === "export" || secret === "import") {
    const download = secret === "export";
    show("title", secret);
    show("description", download ? "separate" : "unlock");
    get(download ? "download" : "upload").hidden = false;
    get("backup").onchange = async event => {
      const field = event.target;
      const file = field.files[0];
      field.value = "";
      if (!file) return;
      if (file.size > 2 * 1024 * 1024) return show("notice", "invalidFile");
      field.disabled = true;
      try {
        const body = await file.text();
        if (!/^SIERUS1_[\w-]{32,}$/.test(body)) {
          field.disabled = false;
          return show("notice", "invalidFile");
        }
        if (await transfer(body) !== 202) return expire();
        get("upload").hidden = true;
        show("title", "sent");
      } catch (_) { expire(); }
    };
    return;
  }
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
      if (await transfer(body) !== 202) return expire();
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
