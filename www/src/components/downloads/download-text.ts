/** The words of /download/ and /de/download/. <b> marks what stands on a screen. Version numbers never stand here: they
 *  come from data/releases.ts. Sources: docs/getting-started.md, client/README.md (Install), client/docs/webos.md,
 *  ios.md, tvos.md and steam-deck.md, client/protocol/desktop/README.md (Installing). */

import { links } from '../../data/links.ts'
import type { Lang } from '../../i18n/routes.ts'

/** The number that leads to the newest nightjar.apk in the app Downloader by AFTVnews. */
export const downloader = '3815143'
/** SHA-256 of the certificate that signs nightjar.apk (client/docs/building.md). */
export const fingerprint = '312ed322c7c29d1aec4fae4a3979ebcb557af44d821d7f4746c0968548eb630b'
export const flatpak = 'flatpak install --user --from https://ramazankara.github.io/nightjar/flatpak/nightjar.flatpakref'
export const homebrew = 'brew install --cask ramazankara/tap/nightjar'
export const deckyUrl = `${links.clientReleases}/latest/download/nightjar-decky.zip`
/** What Homebrew Channel wants, for TVs from 2020 and for those from 2018 and 2019. */
export const lgLists = ['https://ramazankara.github.io/nightjar/webos/repo.json', 'https://ramazankara.github.io/nightjar/webos44/repo.json'] as const

const en = {
  title: 'Downloads for Rubylight and Nightjar',
  description:
    'All downloads for streaming PC games with Rubylight and Nightjar: Windows, Android, Fire TV, Google TV, LG TV, Linux, Steam Deck, Mac and iPhone.',
  heading: 'Which device is it for?',
  lead: 'Rubylight goes on the PC with your games, Nightjar on the device you play on. Every file here is free.',

  pc: {
    title: 'On the PC with your games',
    get: 'Rubylight for Windows',
    steps: 'Every step with pictures',
    elsewhere: 'Open this address on that Windows PC:',
    more: 'What happens there',
    arm: 'Open this address there, on a Windows PC with an Intel or AMD processor:',
  },
  play: {
    title: 'On the device you play on',
    choose: 'Choose a device',
    text: 'Phone, TV, handheld or computer: Nightjar has a file for each.',
    windows: 'Want to play on this PC?',
    windowsGet: 'Nightjar for Windows',
    arm: { title: 'On this PC', get: 'Nightjar for Windows with ARM', text: 'You play on this PC, your games are on another one.' },
    mac: { title: 'On this Mac', get: 'Nightjar for Mac', text: 'macOS asks about it once.', more: 'How to open it' },
    linux: { title: 'On this computer', get: 'Nightjar for Linux', text: 'As a Flatpak, a package or an AppImage.' },
    android: { title: 'On this device', get: 'Download nightjar.apk', text: 'Open the file and allow the installation.', more: 'More about it, and Google Play' },
    ios: { title: 'On your iPhone or iPad', get: 'Two ways to play', text: 'Moonlight from the App Store works with Rubylight, and Nightjar comes as a file.' },
    downloader: { title: 'On this TV', get: 'How to install it', text: 'Get the free Downloader app by AFTVnews and enter this code:' },
    lg: { title: 'On this TV', get: 'Nightjar for LG TVs', text: 'For TVs from 2018 or later.' },
    samsung: { title: 'On this TV', get: 'Play in the TV’s browser', text: 'With Rubylight, you play in the TV’s own browser. You turn that on once, at the PC.' },
  },

  shelf: {
    label: 'All devices',
    names: { rubylight: 'Your PC', android: 'Android', tv: 'Fire TV, Google TV', lg: 'LG TV', windows: 'Windows', linux: 'Steam Deck, Linux', mac: 'Mac', iphone: 'iPhone, iPad' },
  },

  labels: { version: 'Version', follows: 'a newer one follows', last: 'the last one with this file', install: 'Install', first: 'First start', updates: 'Updates', easy: 'Easiest', self: 'Nightjar', x64: 'Intel, AMD', arm: 'ARM', steps: 'Step by step' },

  rubylight: {
    lead: 'For the PC with your games.',
    needs: 'Windows 10 and 11, with Radeon, GeForce or Intel graphics',
    works: 'Find your card',
    get: 'Rubylight for Windows',
    install: 'Open the file and let setup do the rest.',
    updates: 'Rubylight tells you about a new version. When it’s installed is up to you: <b>Settings → This PC → Updates</b>.',
    others: 'Portable version and NVIDIA components',
    portable: {
      title: 'Portable version',
      text: 'Unpack the whole ZIP and open <b>Start Rubylight.exe</b>: it runs without an installation and streams your monitor. If Sunshine, Apollo or Vibepollo is running, close it first. Virtual displays and controllers come with the setup.',
    },
    nvidia: {
      title: 'NVIDIA components',
      text: 'For RTX HDR and RTX Video. Rubylight also fetches them for you, under <b>Settings → Picture → Integrations → NVIDIA components → Download</b>.',
    },
  },

  nightjar: { lead: 'For the device you play on. It works with Sunshine, Apollo and Vibepollo, too.' },

  android: {
    name: 'Android',
    needs: 'Phones, tablets and handhelds with Android 7.1 or newer',
    get: 'Download nightjar.apk',
    install: 'Open the file on your device and allow the installation. It’s one file for all devices.',
    updates: 'Nightjar tells you about a new version and asks before it installs it. For Obtainium, use this address:',
    play: 'Prefer Google Play? You pay once there, and the store installs and updates Nightjar for you.',
    playLink: 'Nightjar on Google Play',
  },
  tv: {
    name: 'Fire TV and Google TV',
    needs: 'TVs, sticks and boxes with Android TV or Google TV on Android 7.1 or newer, or a Fire TV with Fire OS 6 or newer',
    install: 'On the TV, get the free <b>Downloader</b> app by AFTVnews, allow it to install apps, and enter this code:',
    same: 'It leads to the same nightjar.apk that phones use.',
    vega: 'Nightjar runs on Fire OS. <b>Settings → My Fire TV → About</b> tells you which system you have; the newest sticks with Vega OS only take apps from Amazon’s store.',
    play: 'Many TVs also have Nightjar on Google Play. You pay once there, and updates install automatically.',
    updates: 'Nightjar tells you about a new version and asks before it installs it.',
  },
  lg: {
    name: 'LG TV',
    needs: 'TVs from 2018 or later, with webOS 4 or newer',
    install: 'In Homebrew Channel on the TV, open <b>Settings → Repositories</b> and add the address for your TV. Then install Nightjar from the list.',
    from2020: 'TVs from 2020 or later',
    from2018: 'TVs from 2018 and 2019',
    webos5: 'webOS 5 or newer',
    without: 'Or install the .ipk from a computer, with LG’s Developer Mode and webOS Dev Manager. The mode runs for 50 hours at a time, and Dev Manager can renew them for you.',
    updates: 'New versions appear in Homebrew Channel. With Dev Manager, you install the new file like the first one.',
    others: 'The .ipk files',
  },
  windows: {
    name: 'Windows',
    needs: 'Windows 10 or 11, for a PC, laptop or handheld you play on',
    get: 'Nightjar for Windows',
    install: 'Run the file. It installs without administrator rights.',
    updates: '<b>Update now</b> in Nightjar fetches a new version, checks it and installs it.',
    others: 'For ARM processors, or without installation',
    setup: { title: 'Installer', text: 'With an entry in the Start menu, and <b>Update now</b>.' },
    zip: { title: 'ZIP', text: 'Unpack it and start <b>nightjar.exe</b>. For a new version, Nightjar links to the download.' },
  },
  linux: {
    name: 'Steam Deck and Linux',
    needs: 'Intel, AMD or ARM, for example with SteamOS, Ubuntu 22.04, Debian 12, Fedora 36 or newer',
    install: 'The Flatpak is one line in a terminal. The first time, a part of it comes from Flathub:',
    deck: 'On the Steam Deck, do this in Desktop Mode. Then add Nightjar to Steam as a Non-Steam game.',
    updates: 'The Flatpak updates together with your other apps, for example in Discover.',
    others: 'As a .deb, .rpm, AppImage or .tar.gz',
    deb: { title: '.deb', text: 'Debian 12, Ubuntu 22.04 and newer. Nightjar links to new versions.' },
    rpm: { title: '.rpm', text: 'Fedora 36 and newer. Nightjar links to new versions.' },
    appimage: { title: 'AppImage', text: 'Make it executable and start it. It updates itself with <b>Update now</b>.' },
    tar: { title: '.tar.gz', text: 'Unpack it and start <b>./nightjar</b>.' },
    flatpak: { title: '.flatpak', text: 'The Flatpak as a single file. The line above also brings the updates.' },
    arch: 'On Arch Linux and CachyOS, a volunteer looks after <b>nightjar-desktop-bin</b> in the AUR.',
    decky: 'Games in the Quick Access menu, with Decky Loader',
    deckyText: 'In Decky, turn on <b>Developer mode</b>, choose <b>Install Plugin from URL</b> and enter this address. The same address also brings new versions.',
  },
  mac: {
    name: 'Mac',
    needs: 'macOS 13 or newer, with an Apple or Intel processor',
    get: 'Nightjar for Mac',
    install: 'Open the file and drag Nightjar to <b>Applications</b>. Or let Homebrew do it:',
    first: 'macOS asks about apps that Apple hasn’t notarized. On macOS 15 and newer, close the window with <b>Done</b>, open <b>System Settings → Privacy & Security</b> and choose <b>Open Anyway</b>. On macOS 13 and 14, Control-click Nightjar and choose <b>Open</b>.',
    updates: '<b>Update now</b> in Nightjar, or <code>brew upgrade --cask nightjar</code>',
  },
  iphone: {
    name: 'iPhone and iPad',
    needs: 'iOS or iPadOS 16 or newer',
    easy: 'Moonlight from the App Store works with Rubylight.',
    easyLink: 'Moonlight',
    self: 'Nightjar comes as a file you sign and install yourself, with AltStore, SideStore, Sideloadly or Xcode. When it starts, allow <b>Local Network</b>, and it finds your PC.',
    get: 'Nightjar as an .ipa',
    updates: 'Nightjar tells you about a new version. You install it like the first one.',
  },
  appletv: {
    name: 'Apple TV',
    needs: 'Apple TV 4K with tvOS 17 or newer',
    easy: 'Moonlight from the App Store works with Rubylight.',
    self: 'Nightjar comes as a file you sign and install yourself, for example with Sideloadly. With a free Apple Account, you do that once a week.',
    get: 'Nightjar as an .ipa',
    updates: 'Nightjar tells you about a new version. You install it like the first one.',
  },
  samsung: { name: 'Samsung TV', text: 'With Rubylight, you play in the TV’s own browser. You turn that on once, at the PC.', link: 'How that works' },

  check: {
    title: 'Check your download',
    lead: 'The files are on GitHub, and your browser gets them from there. Here’s how to make sure yours is the original.',
    windows: 'The name in Windows',
    windowsText: 'Right-click the setup file of Rubylight or Nightjar and choose <b>Properties → Digital Signatures</b>. The name there is <b>Open Source Developer Ramazan Kara</b>.',
    sum: 'The checksum',
    sumText: 'Open a terminal in the folder with the file and paste the line for your system. The result is the one beside the file’s name in our list.',
    list: 'List for',
    android: 'The certificate of nightjar.apk',
    androidText: 'If you check apps by the certificate they are signed with, this is ours (SHA-256):',
    stores: 'The right places',
    storesText: 'This page and GitHub, and for Nightjar also Google Play. Packages with these names in winget, Scoop, Chocolatey, nixpkgs, Flathub or F-Droid come from somebody else.',
  },
  source: {
    title: 'The source code',
    lead: 'Both are free software under the GNU GPL, version 3. This is the code these versions were made from.',
    apple: 'for Mac, iPhone and iPad',
    licence: 'Read the license',
    older: 'Older versions',
    news: 'What’s new',
  },
}

type DownloadText = typeof en

const de: DownloadText = {
  title: 'Downloads für Rubylight und Nightjar',
  description:
    'Alle Downloads, um PC-Spiele mit Rubylight und Nightjar zu streamen: Windows, Android, Fire TV, Google TV, LG-TV, Linux, Steam Deck, Mac und iPhone.',
  heading: 'Für welches Gerät?',
  lead: 'Rubylight kommt auf den PC mit deinen Spielen, Nightjar auf das Gerät, auf dem du spielst. Alle Dateien hier sind kostenlos.',

  pc: {
    title: 'Auf den PC mit deinen Spielen',
    get: 'Rubylight für Windows',
    steps: 'Jeder Schritt mit Bildern',
    elsewhere: 'Öffne auf diesem Windows-PC die Adresse:',
    more: 'Was dort passiert',
    arm: 'Öffne die Adresse dort, auf einem Windows-PC mit einem Prozessor von Intel oder AMD:',
  },
  play: {
    title: 'Auf das Gerät, auf dem du spielst',
    choose: 'Gerät aussuchen',
    text: 'Handy, Fernseher, Handheld oder Computer: Nightjar hat für jedes eine Datei.',
    windows: 'Du willst an diesem PC spielen?',
    windowsGet: 'Nightjar für Windows',
    arm: { title: 'Auf diesen PC', get: 'Nightjar für Windows mit ARM', text: 'Du spielst an diesem PC, deine Spiele sind auf einem anderen.' },
    mac: { title: 'Auf diesen Mac', get: 'Nightjar für den Mac', text: 'macOS fragt einmal nach.', more: 'So öffnest du es' },
    linux: { title: 'Auf diesen Computer', get: 'Nightjar für Linux', text: 'Als Flatpak, Paket oder AppImage.' },
    android: { title: 'Auf dieses Gerät', get: 'nightjar.apk herunterladen', text: 'Öffne die Datei und erlaube die Installation.', more: 'Mehr dazu, auch zu Google Play' },
    ios: { title: 'Auf dein iPhone oder iPad', get: 'Zwei Wege zum Spielen', text: 'Moonlight aus dem App Store funktioniert mit Rubylight, und Nightjar gibt es als Datei.' },
    downloader: { title: 'Auf diesen Fernseher', get: 'So installierst du es', text: 'Hol dir die kostenlose App Downloader von AFTVnews und gib diesen Code ein:' },
    lg: { title: 'Auf diesen Fernseher', get: 'Nightjar für LG-Fernseher', text: 'Für Fernseher ab 2018.' },
    samsung: { title: 'Auf diesem Fernseher', get: 'Im Browser des Fernsehers spielen', text: 'Mit Rubylight spielst du im Browser des Fernsehers. Das schaltest du einmal am PC ein.' },
  },

  shelf: {
    label: 'Alle Geräte',
    names: { rubylight: 'Dein PC', android: 'Android', tv: 'Fire TV, Google TV', lg: 'LG-Fernseher', windows: 'Windows', linux: 'Steam Deck, Linux', mac: 'Mac', iphone: 'iPhone, iPad' },
  },

  labels: { version: 'Version', follows: 'eine neuere folgt', last: 'die letzte mit dieser Datei', install: 'Installieren', first: 'Erster Start', updates: 'Updates', easy: 'Am einfachsten', self: 'Nightjar', x64: 'Intel, AMD', arm: 'ARM', steps: 'Schritt für Schritt' },

  rubylight: {
    lead: 'Für den PC mit deinen Spielen.',
    needs: 'Windows 10 und 11, mit Radeon-, GeForce- oder Intel-Grafik',
    works: 'Deine Karte finden',
    get: 'Rubylight für Windows',
    install: 'Öffne die Datei und lass das Setup machen.',
    updates: 'Rubylight meldet neue Versionen. Wann sie installiert werden, entscheidest du: <b>Einstellungen → Dieser PC → Updates</b>.',
    others: 'Portable Version und NVIDIA-Komponenten',
    portable: {
      title: 'Portable Version',
      text: 'Entpack die ganze ZIP-Datei und öffne <b>Start Rubylight.exe</b>: Es läuft ohne Installation und streamt deinen Monitor. Läuft Sunshine, Apollo oder Vibepollo, schließ es vorher. Virtuelle Displays und Controller kommen mit dem Setup.',
    },
    nvidia: {
      title: 'NVIDIA-Komponenten',
      text: 'Für RTX HDR und RTX Video. Rubylight holt sie auch selbst, unter <b>Einstellungen → Bild → Integrationen → NVIDIA-Komponenten → Herunterladen</b>.',
    },
  },

  nightjar: { lead: 'Für das Gerät, auf dem du spielst. Funktioniert auch mit Sunshine, Apollo und Vibepollo.' },

  android: {
    name: 'Android',
    needs: 'Handys, Tablets und Handhelds ab Android 7.1',
    get: 'nightjar.apk herunterladen',
    install: 'Öffne die Datei auf deinem Gerät und erlaube die Installation. Es ist eine Datei für alle Geräte.',
    updates: 'Nightjar meldet eine neue Version und fragt, bevor es sie installiert. Für Obtainium nimmst du diese Adresse:',
    play: 'Lieber über Google Play? Dort zahlst du einmal, und der Store kümmert sich um Installation und Updates.',
    playLink: 'Nightjar bei Google Play',
  },
  tv: {
    name: 'Fire TV und Google TV',
    needs: 'Fernseher, Sticks und Boxen mit Android TV oder Google TV ab Android 7.1 oder ein Fire TV mit Fire OS 6 oder neuer',
    install: 'Hol dir auf dem Fernseher die kostenlose App <b>Downloader</b> von AFTVnews, erlaube ihr, Apps zu installieren, und gib diesen Code ein:',
    same: 'Er führt zu derselben nightjar.apk, die auch Handys bekommen.',
    vega: 'Nightjar läuft auf Fire OS. Welches System du hast, steht unter <b>Einstellungen → Mein Fire TV → Info</b>; die neuesten Sticks mit Vega OS nehmen nur Apps aus Amazons Store an.',
    play: 'Viele Fernseher bieten Nightjar auch bei Google Play an. Dort zahlst du einmal, und Updates kommen von allein.',
    updates: 'Nightjar meldet eine neue Version und fragt, bevor es sie installiert.',
  },
  lg: {
    name: 'LG-Fernseher',
    needs: 'Fernseher ab 2018, mit webOS 4 oder neuer',
    install: 'Öffne auf dem Fernseher im Homebrew Channel <b>Settings → Repositories</b> und füge die Adresse für deinen Fernseher hinzu. Danach installierst du Nightjar aus der Liste.',
    from2020: 'Fernseher ab 2020',
    from2018: 'Fernseher von 2018 und 2019',
    webos5: 'webOS 5 oder neuer',
    without: 'Oder du installierst die .ipk von einem Computer aus, mit LGs Entwicklermodus und webOS Dev Manager. Der Modus läuft jeweils 50 Stunden, und Dev Manager kann sie für dich erneuern.',
    updates: 'Neue Versionen erscheinen im Homebrew Channel. Mit Dev Manager installierst du die neue Datei wie die erste.',
    others: 'Die .ipk-Dateien',
  },
  windows: {
    name: 'Windows',
    needs: 'Windows 10 oder 11, für den PC, Laptop oder Handheld, auf dem du spielst',
    get: 'Nightjar für Windows',
    install: 'Starte die Datei. Es geht ohne Administratorrechte.',
    updates: '<b>Jetzt aktualisieren</b> in Nightjar holt eine neue Version, prüft und installiert sie.',
    others: 'Für ARM-Prozessoren oder ohne Installation',
    setup: { title: 'Setup', text: 'Mit Eintrag im Startmenü und <b>Jetzt aktualisieren</b>.' },
    zip: { title: 'ZIP', text: 'Entpacken und <b>nightjar.exe</b> starten. Gibt es eine neue Version, führt Nightjar dich zum Download.' },
  },
  linux: {
    name: 'Steam Deck und Linux',
    needs: 'Intel, AMD oder ARM, zum Beispiel mit SteamOS, Ubuntu 22.04, Debian 12, Fedora 36 oder neuer',
    install: 'Das Flatpak ist eine Zeile im Terminal. Beim ersten Mal kommt ein Teil davon von Flathub:',
    deck: 'Auf dem Steam Deck machst du das im Desktopmodus. Danach fügst du Nightjar in Steam als Steam-fremdes Spiel hinzu.',
    updates: 'Das Flatpak aktualisiert sich zusammen mit deinen anderen Apps, zum Beispiel in Discover.',
    others: 'Als .deb, .rpm, AppImage oder .tar.gz',
    deb: { title: '.deb', text: 'Debian 12, Ubuntu 22.04 und neuer. Nightjar verlinkt neue Versionen.' },
    rpm: { title: '.rpm', text: 'Fedora 36 und neuer. Nightjar verlinkt neue Versionen.' },
    appimage: { title: 'AppImage', text: 'Ausführbar machen und starten. Es aktualisiert sich über <b>Jetzt aktualisieren</b>.' },
    tar: { title: '.tar.gz', text: 'Entpacken und <b>./nightjar</b> starten.' },
    flatpak: { title: '.flatpak', text: 'Das Flatpak als einzelne Datei. Mit der Zeile oben kommen auch die Updates.' },
    arch: 'Für Arch Linux und CachyOS kümmert sich ein Freiwilliger im AUR um <b>nightjar-desktop-bin</b>.',
    decky: 'Spiele im Schnellzugriff, mit Decky Loader',
    deckyText: 'Schalte in Decky <b>Developer mode</b> ein, wähle <b>Install Plugin from URL</b> und gib diese Adresse ein. Über dieselbe Adresse kommen auch neue Versionen.',
  },
  mac: {
    name: 'Mac',
    needs: 'macOS 13 oder neuer, mit Apple- oder Intel-Prozessor',
    get: 'Nightjar für den Mac',
    install: 'Öffne die Datei und zieh Nightjar in den Ordner <b>Programme</b>. Oder lass es Homebrew machen:',
    first: 'Bei Apps, die Apple nicht beglaubigt hat, fragt macOS nach. Ab macOS 15 schließt du das Fenster mit <b>Fertig</b>, öffnest <b>Systemeinstellungen → Datenschutz & Sicherheit</b> und wählst <b>Dennoch öffnen</b>. Unter macOS 13 und 14 klickst du Nightjar mit gedrückter Control-Taste an und wählst <b>Öffnen</b>.',
    updates: '<b>Jetzt aktualisieren</b> in Nightjar oder <code>brew upgrade --cask nightjar</code>',
  },
  iphone: {
    name: 'iPhone und iPad',
    needs: 'iOS oder iPadOS 16 oder neuer',
    easy: 'Moonlight aus dem App Store funktioniert mit Rubylight.',
    easyLink: 'Moonlight',
    self: 'Nightjar gibt es als Datei, die du selbst signierst und installierst, mit AltStore, SideStore, Sideloadly oder Xcode. Erlaube beim Start <b>Lokales Netzwerk</b>, und es findet deinen PC.',
    get: 'Nightjar als .ipa',
    updates: 'Nightjar meldet eine neue Version. Du installierst sie wie die erste.',
  },
  appletv: {
    name: 'Apple TV',
    needs: 'Apple TV 4K mit tvOS 17 oder neuer',
    easy: 'Moonlight aus dem App Store funktioniert mit Rubylight.',
    self: 'Nightjar gibt es als Datei, die du selbst signierst und installierst, zum Beispiel mit Sideloadly. Mit einem kostenlosen Apple Account machst du das einmal pro Woche.',
    get: 'Nightjar als .ipa',
    updates: 'Nightjar meldet eine neue Version. Du installierst sie wie die erste.',
  },
  samsung: { name: 'Samsung-Fernseher', text: 'Mit Rubylight spielst du im Browser des Fernsehers. Das schaltest du einmal am PC ein.', link: 'So geht das' },

  check: {
    title: 'Prüf deinen Download',
    lead: 'Die Dateien liegen bei GitHub, und dein Browser holt sie von dort. So stellst du sicher, dass du das Original hast.',
    windows: 'Der Name in Windows',
    windowsText: 'Klick mit der rechten Maustaste auf die Setup-Datei von Rubylight oder Nightjar und wähl <b>Eigenschaften → Digitale Signaturen</b>. Dort steht <b>Open Source Developer Ramazan Kara</b>.',
    sum: 'Die Prüfsumme',
    sumText: 'Öffne ein Terminal im Ordner mit der Datei und füge die Zeile für dein System ein. Das Ergebnis steht in unserer Liste neben dem Namen der Datei.',
    list: 'Liste für',
    android: 'Das Zertifikat der nightjar.apk',
    androidText: 'Prüfst du Apps anhand des Zertifikats, mit dem sie signiert sind? Das ist unseres (SHA-256):',
    stores: 'Die richtigen Orte',
    storesText: 'Diese Seite und GitHub, für Nightjar auch Google Play. Pakete, die bei winget, Scoop, Chocolatey, nixpkgs, Flathub oder F-Droid so heißen, kommen von jemand anderem.',
  },
  source: {
    title: 'Der Quellcode',
    lead: 'Beide sind freie Software unter der GNU GPL, Version 3. Aus diesem Code sind diese Versionen entstanden.',
    apple: 'für Mac, iPhone und iPad',
    licence: 'Lizenz lesen',
    older: 'Ältere Versionen',
    news: 'Was ist neu?',
  },
}

export const downloadText: Record<Lang, DownloadText> = { en, de }
