/** The words of /pc/ and /de/pc/: what the PC gives, then the way to the first game. Buttons and settings are quoted
 *  exactly as Windows, setup and the settings page show them. What a feature is called and does stands in
 *  data/features.ts. */

import type { Lang } from '../../i18n/routes.ts'

export const signer = 'Open Source Developer Ramazan Kara'

/** Eight things the PC does for every device in the house, each in a little room of its own. */
export const wall = {
  title: { en: 'Install it once. Get all of this.', de: 'Einmal installiert, alles dabei.' },
  lead: {
    en: 'Rubylight starts with Windows and works in the background, while you sit wherever you like.',
    de: 'Rubylight startet mit Windows und arbeitet im Hintergrund. Du sitzt, wo du willst.',
  },
  features: ['hdr', 'workstation', 'power', 'monitors-back', 'split-screen', 'steam-accounts', 'backup', 'own-screen'],
}

/** The settings page, with three features beside its picture. */
export const glance = {
  title: { en: 'Everything at a glance, in your browser.', de: 'Alles auf einen Blick, im Browser.' },
  features: ['stream-details', 'settings-page', 'device-rights'],
}

const en = {
  title: 'Rubylight for Windows: your PC games on every screen',
  description: 'Get Rubylight free for Windows 10 and 11, and play your PC games on every screen you own: up to 8K and 500 fps, HDR, surround sound and any controller.',
  heading: 'The PC your whole house plays on.',
  lead: 'Install Rubylight once, and your games are on every screen: in up to 8K and HDR, with surround sound and the controller you already have.',
  picture: 'A paper house, cut open. The PC glows in the attic, and somebody plays in every room.',

  windows: {
    get: 'Download Rubylight for Windows',
    signed: 'Signed by',
    needs: 'For Windows 10 and 11, with Radeon, GeForce or Intel graphics.',
    works: 'Find your card',
  },
  phone: {
    one: 'On your PC: Rubylight',
    send: 'Send the link to my PC',
    copy: 'Copy the link',
    copied: 'Link copied',
    or: 'Or open this address there:',
    there: 'Open this address there:',
    share: 'Open this on the PC with your games.',
    two: 'On this device: Nightjar',
    get: 'Get Nightjar',
    already: 'Sunshine, Apollo or Vibepollo already running on your PC? Nightjar works with them, too: start right here.',
    ios: 'Get Moonlight from the App Store and play: it works with Rubylight. Nightjar for iPhone and iPad comes as a file you install yourself, for example with AltStore.',
  },
  other: {
    needs: 'Rubylight goes on the Windows PC with your games.',
    arm: 'Rubylight goes on a Windows PC with an Intel or AMD processor.',
    there: 'Open rubylight.de/pc there.',
    mac: 'And you can play on this Mac, with Nightjar.',
    linux: 'And you can play on this computer, with Nightjar.',
    here: 'And you can play on this PC, with Nightjar.',
    getMac: 'Get Nightjar for this Mac',
    getLinux: 'Get Nightjar for Linux',
    getArm: 'Get Nightjar for this PC',
    getAny: 'Choose a device',
    file: 'Download the Windows file here',
  },

  steps: { heading: 'From the download to your first game', lead: 'Three steps at the PC, then three with the device you play on.' },

  open: {
    title: 'Open the file',
    text: [
      `Double-click it. If Windows shows a blue window first, choose <b>More info</b>. The name <b>${signer}</b> tells you that it’s the real file. Then choose <b>Run anyway</b>.`,
      'Windows asks once more whether the app may make changes. You’ll see the same name there. Choose <b>Yes</b>.',
    ],
    small: 'Windows shows the blue window for new versions until enough people have installed them. If your browser holds the file back, you can keep it: in Edge, that’s under the three dots beside the download.',
    picture: `What Windows may show: “Windows protected your PC”, with ${signer} as the publisher and the button “Run anyway”.`,
    note: 'Check this name',
    dialog: {
      title: 'Windows protected your PC',
      text: 'Microsoft Defender SmartScreen prevented an unrecognized app from starting. Running this app might put your PC at risk.',
      app: 'App:',
      publisher: 'Publisher:',
      run: 'Run anyway',
      dont: 'Don’t run',
    },
  },

  setup: {
    title: 'Let setup do the rest',
    text: [
      'Leave everything as it is and choose <b>Next</b>: that suits most PCs. Setup adds a virtual display, a virtual controller, a firewall rule, and a service that starts Rubylight with Windows. Before it begins, it names the certificates that come with them.',
    ],
    small: 'On Windows 11 23H2 and newer, your games open on the virtual display. On older versions, Rubylight streams your monitor.',
    picture: 'Setup’s first window: “Install Rubylight”, with the install folder, a box for the virtual controller’s driver and the button “Next”.',
    asks: 'What it asks',
    questions: [
      { says: 'Install the virtual gamepad driver for controllers', means: 'This lets you play with a controller. Leave it checked.' },
      { says: 'Install USB audio and haptics support', means: 'For the fine vibration and the sound of a DualSense or Steam Deck. A restart may follow.' },
      { says: 'Turn on Wake-on-LAN', means: 'Check the box, and your device can wake the PC over its network cable.' },
    ],
    old: 'What is butterpollo.exe?',
    oldText: 'That’s Rubylight. It was called Butterpollo until October 2026, and the program file still is.',
  },

  change: {
    title: 'Already have Sunshine, Apollo or Vibepollo on this PC?',
    text: 'Then setup asks first, and both answers are fine.',
    replace: {
      button: 'Replace Sunshine (uninstalls it)',
      title: 'Replace it',
      text: 'Setup brings over your settings, games and paired devices and uninstalls the old program. Your devices stay paired, and you sign in with the name and password you had there.',
      small: 'Want a way back? Copy the old program’s config folder first.',
    },
    keep: {
      button: 'Keep Sunshine and install alongside',
      title: 'Try it alongside',
      text: 'The old program stays as it is. Rubylight gets its own ports, and you pair the devices you want to try it on. They find it as “<i>name of your PC</i> (Rubylight)”.',
      small: 'Its settings page is then at https://localhost:48590, or at the address setup shows.',
    },
  },

  account: {
    title: 'Choose a name and a password',
    text: [
      'Setup ends with <b>Open Rubylight Console</b>. That opens Rubylight’s settings page, on this PC at <b>https://localhost:47990</b>.',
      'The name and password protect that page, and both stay on this PC, with no sign-up anywhere.',
    ],
    small: 'Do this at the PC itself. From then on, the page opens on your phone as well, anywhere on your home network.',
    picture: 'Rubylight’s settings page on the first visit: “Set up Rubylight”, with fields for a username and a password.',
    form: {
      title: 'Set up Rubylight',
      text: 'Choose a username and password for this PC. Then pair a device and play.',
      name: 'Username',
      password: 'Password',
      hint: 'At least 8 characters.',
      again: 'Confirm password',
      button: 'Create account',
    },
  },

  device: {
    title: 'Get Nightjar',
    camera: 'Point your phone’s camera at the code, or open this address on the device:',
    open: 'Open this address on the device you want to play on:',
    code: 'QR code with the address of the Nightjar page',
    files: 'All files',
    moonlight: 'Already playing with Moonlight? It works with Rubylight, too.',
    more: 'More about this',
  },

  pair: {
    title: 'Pair the two',
    text: ['On the same network, your device finds the PC automatically.'],
    scan: {
      title: 'With the camera',
      for: 'Android, iPhone and iPad',
      text: 'The settings page shows a code. In Nightjar, choose <b>Add PC</b>, then <b>Scan QR code</b>. The code works once, for three minutes.',
      picture: 'The settings page shows a QR code, and a phone with Nightjar scans it.',
    },
    pin: {
      title: 'With four digits',
      for: 'TVs, computers and Moonlight',
      text: 'Choose your PC on the device. It shows a PIN, and you enter that on the settings page under <b>Devices</b>.',
      picture: 'A television shows a four-digit PIN, and the same digits are entered on the settings page.',
    },
    screen: { drawn: 'This is a picture. The real code is on your PC’s settings page.', scan: 'Scan with Nightjar', once: 'Works once, for 2:43.', pin: 'PIN', device: 'Bedroom TV', asked: 'Requested 6 s ago', approve: 'Approve' },
  },

  play: {
    title: 'Play',
    text: [
      'Your installed games from Steam, Epic, GOG, Xbox and others are already there, with their covers. Choose one: it starts on your PC, and you play it where you are.',
      '<b>Disconnect</b> leaves the game running on the PC, so you can continue later or on another device. <b>Quit game</b> closes it.',
    ],
    small: 'A good start on Wi-Fi is 1080p at 60 fps. Then turn it up.',
    picture: 'The same game from the PC, on a television and on a handheld in front of it.',
  },

  dark: {
    title: 'You play. Your desk goes dark.',
    text: 'On Windows 11, the PC’s monitors switch off as soon as you play on another screen. Afterwards they come back, arranged as before.',
    picture: 'A paper house, cut open. In one room the PC is running, in the other somebody plays its game on the television.',
    where: 'Someone still working there? On the settings page, choose',
    path: ['Settings', 'Essentials', 'Monitors while streaming', 'Stay on'],
    then: 'and then <b>Save changes</b>.',
    setting: 'Monitors while streaming',
    off: 'Turn off',
    on: 'Stay on',
  },

  help: {
    title: 'Help for the first evening',
    items: [
      { title: 'The device doesn’t find the PC', text: 'Check that both are on the same network and that neither is on a guest Wi-Fi. You can also add the PC by its address: the settings page shows it under <b>PC details</b> on <b>Home</b>. If that page warns that a Windows Firewall rule blocks Rubylight, delete the rule for butterpollo.exe that blocks it.', anchor: 'moonlight-cannot-find-or-pair-with-the-pc' },
      { title: 'The settings page doesn’t open', text: 'Open <b>Rubylight</b> from the Start menu: it leads to the right address and offers to start the service if that has stopped. If that doesn’t help, the help page shows how setup repairs an installation.', anchor: 'the-console-will-not-open-or-a-port-is-occupied' },
      { title: 'Setup says this PC can’t run Rubylight', text: 'Windows is usually missing the full driver for the graphics card. Get it from AMD, NVIDIA or Intel, restart the PC if it asks, and run setup again.', anchor: 'setup-or-the-host-says-this-pc-cannot-run-rubylight' },
      { title: 'The picture breaks up or the connection drops', text: 'That’s nearly always the connection to the device. Use 5 GHz Wi-Fi closer to the router or a cable, and lower the bitrate in the app.', anchor: 'the-stream-breaks-up-drops-or-times-out-on-the-network' },
      { title: 'The picture stays black', text: 'Sign in to Windows at the PC first. Then look under <b>PC details</b> on <b>Home</b>: <b>Screen capture</b>, <b>Video encoder</b> and <b>Virtual display</b> say there whether they are ready.', anchor: 'black-picture-no-display-or-wgc-fails' },
      { title: 'The controller does nothing', text: 'It needs the virtual controller. If you left out its driver, run setup again and check the box. Otherwise, look on the settings page at what the device may do: <b>Devices</b>, then <b>Settings</b> beside its name.', anchor: 'a-controller-or-other-input-does-nothing' },
      { title: 'I want to remove Rubylight again', text: 'Uninstall it like any other program, in Windows under <b>Settings → Apps</b>. Your settings and paired devices stay, in case you come back, unless you check <b>Factory reset</b>.', guide: 'upgrading' },
    ],
    more: 'Read the full answer',
    all: 'All help',
    ask: 'Report a problem',
  },

  files: {
    title: 'The file',
    file: 'File',
    signer: 'Signed by',
    check: 'Checksums',
    source: 'Source code',
    licence: 'GPL-3.0',
    other: 'Portable version, older versions and how to check a download',
    price: 'Rubylight is free, without ads and without sign-up.',
  },
}

export type PcText = typeof en

const de: PcText = {
  title: 'Rubylight für Windows: deine PC-Spiele auf jedem Bildschirm',
  description: 'Rubylight kostenlos für Windows 10 und 11: Spiel deine PC-Spiele auf jedem Bildschirm, mit bis zu 8K und 500 fps, HDR, Surround-Ton und jedem Controller.',
  heading: 'Der PC, auf dem das ganze Haus spielt.',
  lead: 'Installier Rubylight einmal, und deine Spiele sind auf jedem Bildschirm: in bis zu 8K und HDR, mit Surround-Ton und dem Controller, den du schon hast.',
  picture: 'Ein aufgeschnittenes Papierhaus. Unter dem Dach leuchtet der PC, und in jedem Zimmer spielt jemand.',

  windows: {
    get: 'Rubylight für Windows herunterladen',
    signed: 'Signiert von',
    needs: 'Für Windows 10 und 11, mit Radeon-, GeForce- oder Intel-Grafik.',
    works: 'Deine Karte finden',
  },
  phone: {
    one: 'Auf deinem PC: Rubylight',
    send: 'Link an meinen PC schicken',
    copy: 'Link kopieren',
    copied: 'Link kopiert',
    or: 'Oder öffne dort diese Adresse:',
    there: 'Öffne dort diese Adresse:',
    share: 'Auf dem PC mit deinen Spielen öffnen.',
    two: 'Auf diesem Gerät: Nightjar',
    get: 'Nightjar holen',
    already: 'Läuft auf deinem PC schon Sunshine, Apollo oder Vibepollo? Damit funktioniert Nightjar auch: Fang gleich hier an.',
    ios: 'Hol dir Moonlight aus dem App Store und spiel los: Es funktioniert mit Rubylight. Nightjar für iPhone und iPad gibt es als Datei, die du selbst installierst, zum Beispiel mit AltStore.',
  },
  other: {
    needs: 'Rubylight kommt auf den Windows-PC mit deinen Spielen.',
    arm: 'Rubylight kommt auf einen Windows-PC mit einem Prozessor von Intel oder AMD.',
    there: 'Öffne dort rubylight.de/pc.',
    mac: 'Und auf diesem Mac kannst du spielen, mit Nightjar.',
    linux: 'Und auf diesem Computer kannst du spielen, mit Nightjar.',
    here: 'Und auf diesem PC kannst du spielen, mit Nightjar.',
    getMac: 'Nightjar für diesen Mac holen',
    getLinux: 'Nightjar für Linux holen',
    getArm: 'Nightjar für diesen PC holen',
    getAny: 'Gerät aussuchen',
    file: 'Die Windows-Datei hier herunterladen',
  },

  steps: { heading: 'Vom Download bis zum ersten Spiel', lead: 'Drei Schritte am PC, dann drei mit dem Gerät, auf dem du spielst.' },

  open: {
    title: 'Öffne die Datei',
    text: [
      `Doppelklick darauf. Zeigt Windows zuerst ein blaues Fenster, klick auf <b>Weitere Informationen</b>. Am Namen <b>${signer}</b> erkennst du die echte Datei. Dann klickst du auf <b>Trotzdem ausführen</b>.`,
      'Danach fragt Windows, ob die App Änderungen an deinem Gerät vornehmen darf. Dort steht derselbe Name, und du klickst auf <b>Ja</b>.',
    ],
    small: 'Das blaue Fenster zeigt Windows bei neuen Versionen, bis genug Leute sie installiert haben. Hält dein Browser die Datei zurück, kannst du sie behalten: In Edge geht das über die drei Punkte neben dem Download.',
    picture: `Was Windows vielleicht zeigt: „Der Computer wurde durch Windows geschützt“, mit ${signer} als Herausgeber und der Schaltfläche „Trotzdem ausführen“.`,
    note: 'Auf diesen Namen achten',
    dialog: {
      title: 'Der Computer wurde durch Windows geschützt',
      text: 'Von Microsoft Defender SmartScreen wurde der Start einer unbekannten App verhindert. Die Ausführung dieser App stellt u. U. ein Risiko für den PC dar.',
      app: 'App:',
      publisher: 'Herausgeber:',
      run: 'Trotzdem ausführen',
      dont: 'Nicht ausführen',
    },
  },

  setup: {
    title: 'Lass das Setup machen',
    text: [
      'Das Setup spricht Englisch. Lass alles, wie es ist, und klick auf <b lang="en">Next</b>: Das passt für die meisten PCs. Es richtet ein virtuelles Display, einen virtuellen Controller, eine Firewallregel und einen Dienst ein, der Rubylight mit Windows startet. Bevor es losgeht, nennt es die Zertifikate, die dazukommen.',
    ],
    small: 'Ab Windows 11 23H2 öffnen sich deine Spiele auf dem virtuellen Display. Mit einem älteren Windows streamt Rubylight deinen Monitor.',
    picture: 'Das erste Fenster des Setups auf Englisch: „Install Rubylight“, mit dem Ordner, einem Häkchen für den Treiber des virtuellen Controllers und der Schaltfläche „Next“.',
    asks: 'Was es fragt',
    questions: [
      { says: 'Install the virtual gamepad driver for controllers', means: 'Damit spielst du mit einem Controller. Lass das Häkchen stehen.' },
      { says: 'Install USB audio and haptics support', means: 'Für die feine Vibration und den Ton von DualSense und Steam Deck. Danach kann ein Neustart kommen.' },
      { says: 'Turn on Wake-on-LAN', means: 'Setz das Häkchen, und dein Gerät kann den PC über sein Netzwerkkabel aufwecken.' },
    ],
    old: 'Was ist butterpollo.exe?',
    oldText: 'Das ist Rubylight. Bis Oktober 2026 hieß es Butterpollo, und die Programmdatei heißt noch so.',
  },

  change: {
    title: 'Hast du auf diesem PC schon Sunshine, Apollo oder Vibepollo?',
    text: 'Dann fragt das Setup vorher, und beide Antworten sind in Ordnung.',
    replace: {
      button: 'Replace Sunshine (uninstalls it)',
      title: 'Ersetzen',
      text: 'Das Setup übernimmt Einstellungen, Spiele und gekoppelte Geräte und deinstalliert das alte Programm. Deine Geräte bleiben gekoppelt, und du meldest dich mit dem Namen und Passwort aus dem alten Programm an.',
      small: 'Du willst zurückkönnen? Kopiere vorher den Ordner config des alten Programms.',
    },
    keep: {
      button: 'Keep Sunshine and install alongside',
      title: 'Daneben ausprobieren',
      text: 'Das alte Programm bleibt, wie es ist. Rubylight bekommt eigene Ports, und du koppelst die Geräte, auf denen du es ausprobieren willst. Sie finden es als „<i>Name deines PCs</i> (Rubylight)“.',
      small: 'Die Einstellungsseite steht dann unter https://localhost:48590 oder unter der Adresse, die das Setup nennt.',
    },
  },

  account: {
    title: 'Wähle Name und Passwort',
    text: [
      'Am Ende klickst du auf <b lang="en">Open Rubylight Console</b>. Das öffnet die Einstellungsseite von Rubylight, auf diesem PC unter <b>https://localhost:47990</b>.',
      'Name und Passwort schützen diese Seite, und beides bleibt auf diesem PC, ganz ohne Registrierung.',
    ],
    small: 'Das machst du am PC selbst. Danach geht die Seite auch auf deinem Handy auf, überall in deinem Heimnetz.',
    picture: 'Die Einstellungsseite von Rubylight beim ersten Besuch: „Rubylight einrichten“, mit Feldern für Benutzername und Passwort.',
    form: {
      title: 'Rubylight einrichten',
      text: 'Wähle Benutzername und Passwort für diesen PC. Danach koppelst du ein Gerät und spielst los.',
      name: 'Benutzername',
      password: 'Passwort',
      hint: 'Mindestens 8 Zeichen.',
      again: 'Passwort bestätigen',
      button: 'Konto anlegen',
    },
  },

  device: {
    title: 'Hol dir Nightjar',
    camera: 'Halte die Kamera deines Handys auf den Code oder öffne diese Adresse auf dem Gerät:',
    open: 'Öffne diese Adresse auf dem Gerät, auf dem du spielen willst:',
    code: 'QR-Code mit der Adresse der Nightjar-Seite',
    files: 'Alle Dateien',
    moonlight: 'Du spielst schon mit Moonlight? Das funktioniert mit Rubylight auch.',
    more: 'Mehr dazu',
  },

  pair: {
    title: 'Kopple die beiden',
    text: ['Im selben Netzwerk findet dein Gerät den PC von selbst.'],
    scan: {
      title: 'Mit der Kamera',
      for: 'Android, iPhone und iPad',
      text: 'Die Einstellungsseite zeigt einen Code. Tippe in Nightjar auf <b>PC hinzufügen</b> und dann auf <b>QR-Code scannen</b>. Der Code gilt einmal und drei Minuten lang.',
      picture: 'Die Einstellungsseite zeigt einen QR-Code, und ein Handy mit Nightjar scannt ihn.',
    },
    pin: {
      title: 'Mit vier Ziffern',
      for: 'Fernseher, Computer und Moonlight',
      text: 'Wähle auf dem Gerät deinen PC aus. Es zeigt eine PIN, und die gibst du auf der Einstellungsseite unter <b>Geräte</b> ein.',
      picture: 'Ein Fernseher zeigt eine vierstellige PIN, und dieselben Ziffern stehen auf der Einstellungsseite.',
    },
    screen: { drawn: 'Das ist ein Bild. Der echte Code steht auf der Einstellungsseite deines PCs.', scan: 'Mit Nightjar scannen', once: 'Gilt einmal, noch 2:43.', pin: 'PIN', device: 'Fernseher im Schlafzimmer', asked: 'Vor 6 s angefragt', approve: 'Zulassen' },
  },

  play: {
    title: 'Spiel los',
    text: [
      'Deine installierten Spiele von Steam, Epic, GOG, Xbox und anderen sind schon da, mit ihren Covern. Wähl eins aus: Es startet auf deinem PC, und du spielst es dort, wo du bist.',
      '<b>Trennen</b> lässt das Spiel auf dem PC weiterlaufen, und du spielst später oder auf einem anderen Gerät weiter. <b>Spiel beenden</b> schließt es.',
    ],
    small: 'Ein guter Anfang im WLAN sind 1080p mit 60 Bildern pro Sekunde. Dann dreh auf.',
    picture: 'Dasselbe Spiel vom PC, auf einem Fernseher und auf einem Handheld davor.',
  },

  dark: {
    title: 'Du spielst. Am Schreibtisch wird es dunkel.',
    text: 'Unter Windows 11 gehen die Monitore am PC aus, sobald du auf einem anderen Bildschirm spielst. Danach sind sie wieder da, angeordnet wie vorher.',
    picture: 'Ein aufgeschnittenes Haus aus Papier. In einem Zimmer läuft der PC, im anderen spielt jemand sein Spiel am Fernseher.',
    where: 'Dort arbeitet noch jemand? Dann wähl auf der Einstellungsseite',
    path: ['Einstellungen', 'Grundlagen', 'Monitore beim Streamen', 'An lassen'],
    then: 'und danach <b>Änderungen speichern</b>.',
    setting: 'Monitore beim Streamen',
    off: 'Ausschalten',
    on: 'An lassen',
  },

  help: {
    title: 'Hilfe für den ersten Abend',
    items: [
      { title: 'Das Gerät findet den PC nicht', text: 'Prüfe, ob beide im selben Netzwerk sind und keins davon im Gast-WLAN. Du kannst den PC auch über seine Adresse hinzufügen: Sie steht auf der Einstellungsseite auf <b>Start</b> unter <b>PC-Details</b>. Warnt die Seite, dass eine Regel der Windows-Firewall Rubylight blockiert, lösch die blockierende Regel für butterpollo.exe.', anchor: 'moonlight-cannot-find-or-pair-with-the-pc' },
      { title: 'Die Einstellungsseite geht nicht auf', text: 'Öffne <b>Rubylight</b> im Startmenü: Das führt zur richtigen Adresse und bietet an, den Dienst zu starten, falls er nicht läuft. Hilft das nicht, zeigt die Hilfeseite, wie das Setup eine Installation repariert.', anchor: 'the-console-will-not-open-or-a-port-is-occupied' },
      { title: 'Das Setup sagt, dieser PC kann Rubylight nicht ausführen', text: 'Meist fehlt Windows der vollständige Treiber für die Grafikkarte. Hol ihn dir von AMD, NVIDIA oder Intel, starte den PC neu, falls Windows das will, und führe das Setup noch einmal aus.', anchor: 'setup-or-the-host-says-this-pc-cannot-run-rubylight' },
      { title: 'Das Bild zerfällt oder die Verbindung bricht ab', text: 'Das liegt fast immer an der Verbindung zum Gerät. Nimm 5-GHz-WLAN näher am Router oder ein Kabel und stell in der App eine niedrigere Bitrate ein.', anchor: 'the-stream-breaks-up-drops-or-times-out-on-the-network' },
      { title: 'Das Bild bleibt schwarz', text: 'Melde dich zuerst am PC bei Windows an. Sieh dann auf <b>Start</b> unter <b>PC-Details</b> nach: <b>Bildschirmaufnahme</b>, <b>Video-Encoder</b> und <b>Virtuelles Display</b> sagen dort, ob sie bereit sind.', anchor: 'black-picture-no-display-or-wgc-fails' },
      { title: 'Der Controller tut nichts', text: 'Dafür ist der virtuelle Controller nötig. Hast du seinen Treiber weggelassen, führe das Setup noch einmal aus und setz das Häkchen. Sonst sieh auf der Einstellungsseite nach, was das Gerät darf: <b>Geräte</b>, dann <b>Einstellungen</b> neben seinem Namen.', anchor: 'a-controller-or-other-input-does-nothing' },
      { title: 'Ich will Rubylight wieder entfernen', text: 'Deinstalliere es wie jedes andere Programm, in Windows unter <b>Einstellungen → Apps</b>. Deine Einstellungen und gekoppelten Geräte bleiben für den Fall, dass du zurückkommst, außer du setzt das Häkchen bei <b lang="en">Factory reset</b>.', guide: 'upgrading' },
    ],
    more: 'Die ganze Antwort (Englisch)',
    all: 'Alle Hilfeseiten (Englisch)',
    ask: 'Problem melden',
  },

  files: {
    title: 'Die Datei',
    file: 'Datei',
    signer: 'Signiert von',
    check: 'Prüfsummen',
    source: 'Quellcode',
    licence: 'GPL-3.0',
    other: 'Portable Version, ältere Versionen und wie du einen Download prüfst',
    price: 'Rubylight ist kostenlos, ohne Werbung und ohne Registrierung.',
  },
}

export const pcText: Record<Lang, PcText> = { en, de }
