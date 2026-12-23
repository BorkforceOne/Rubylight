/** The home page's words after the black part: the apps, the wall of features, what players say, switching, one's own PC and
 *  screen, who makes this, questions, and the morning. An answer says what works; what to do for it stands behind its link.
 *  docs/, client/docs/ and README.md are the sources. */

import { ready, said } from '../../data/one.ts'
import type { Text } from '../../data/text.ts'
import { checked } from '../../data/version.ts'
import type { Route } from '../../i18n/routes.ts'

/** A link inside this site: a guide with an anchor, or a page. */
export interface Way {
  text: Text
  guide?: string
  route?: Route
  anchor?: string
}

export const apps = {
  title: { en: 'What you’ll see', de: 'So sieht es aus' },
  lead: {
    en: 'Nightjar looks and works the same on every device, with a controller, a remote, a mouse or a finger. On the PC, Rubylight has a settings page in the browser.',
    de: 'Nightjar sieht auf jedem Gerät gleich aus und lässt sich mit Controller, Fernbedienung, Maus oder Finger bedienen. Auf dem PC hat Rubylight eine Einstellungsseite im Browser.',
  },
  sample: { en: `Version ${checked.version} with a sample library. The games in it are made up.`, de: `Version ${checked.version} mit einer Beispielbibliothek. Die Spiele darin sind erfunden.` },
  list: { en: 'Pictures of the apps', de: 'Bilder der Apps' },
  /** By the picture's name in data/shots.ts. */
  pictures: [
    { id: 'tv-home', name: { en: 'On the TV', de: 'Am Fernseher' }, text: { en: 'The game you played last is on top. Below it are the games of all your PCs, whichever launcher they come from.', de: 'Ganz oben steht das Spiel, das du zuletzt gespielt hast. Darunter kommen die Spiele all deiner PCs, egal aus welchem Launcher.' } },
    { id: 'handheld-center', name: { en: 'Over the game', de: 'Über dem Spiel' }, text: { en: 'The Control Center opens over the running game: picture, sound, guests, and the way out.', de: 'Das Kontrollzentrum öffnet sich über dem laufenden Spiel: Bild, Ton, Gäste und der Weg hinaus.' } },
    { id: 'phone-home', name: { en: 'On the phone', de: 'Auf dem Handy' }, text: { en: 'The same games on the phone, in the order you know from the TV.', de: 'Dieselben Spiele auf dem Handy, in derselben Reihenfolge wie am Fernseher.' } },
    { id: 'desktop-home', name: { en: 'On a computer', de: 'Am Computer' }, text: { en: 'On Windows, Mac and Linux, Nightjar is a window like any other, or fills the screen.', de: 'Unter Windows, macOS und Linux ist Nightjar ein Fenster wie jedes andere oder füllt den Bildschirm.' } },
    { id: 'console-home', name: { en: 'On the PC', de: 'Auf dem PC' }, text: { en: 'Rubylight’s settings page shows who is playing, and pairs new devices.', de: 'Die Einstellungsseite von Rubylight zeigt, wer gerade spielt, und koppelt neue Geräte.' } },
  ] satisfies { id: string; name: Text; text: Text }[],
  more: { en: 'More about Nightjar', de: 'Mehr über Nightjar' },
}

/** Twelve features, each with an object of its own (src/assets/boxes, made by scene/boxes.py). Their words come from
 *  data/features.ts. */
export const wall = {
  title: { en: 'There’s a lot more inside.', de: 'Da steckt noch viel mehr drin.' },
  lead: { en: 'Twelve of {n} features, each in its own little room.', de: 'Zwölf von {n} Funktionen, jede in ihrem eigenen kleinen Zimmer.' },
  features: ['library', 'continue-here', 'clips', 'surround', 'dualsense', 'frame-warp', 'steam-accounts', 'suspend', 'stream-doctor', 'files', 'curtain', 'assistant'],
}

/** Said in public and collected in the two READMEs, word for word. */
export const voices = {
  title: { en: 'What players say', de: 'Was Spieler sagen' },
  list: [
    { words: 'Nightjar is currently my favourite Android client. I really love its modern, clean UI. It feels great to use!', who: 'daniel7277' },
    { words: 'My Xbox Series X streaming at 4K120 HEVC HDR has been extremely stable.', who: 'j-scrizz' },
    { words: 'The integrated library, session controls, and host-aware options make it feel like a complete console experience.', who: 'tylerlane' },
  ],
  more: { en: 'More from players', de: 'Weitere Stimmen (Englisch)' },
}

export const switching = {
  title: { en: 'Coming from Sunshine, Apollo or Vibepollo?', de: 'Du kommst von Sunshine, Apollo oder Vibepollo?' },
  lead: { en: 'Setup finds the old program on your PC and asks what to do with it.', de: 'Das Setup findet das alte Programm auf deinem PC und fragt, was damit geschehen soll.' },
  ways: [
    {
      id: 'replace',
      name: { en: 'Replace it', de: 'Ersetzen' },
      text: {
        en: 'Rubylight brings over your settings, games and paired devices and uninstalls the old program. Your devices stay paired.',
        de: 'Rubylight übernimmt Einstellungen, Spiele und gekoppelte Geräte und deinstalliert das alte Programm. Deine Geräte bleiben gekoppelt.',
      },
      picture: { en: 'All four devices are now tied to Rubylight.', de: 'Alle vier Geräte hängen jetzt an Rubylight.' },
    },
    {
      id: 'beside',
      name: { en: 'Try it alongside', de: 'Daneben ausprobieren' },
      text: {
        en: 'Nothing changes in the old program, and nothing is imported. Rubylight gets its own ports, and you pair the devices you want to try it on.',
        de: 'Am alten Programm ändert sich nichts, und es wird nichts übernommen. Rubylight bekommt eigene Ports, und du koppelst die Geräte, auf denen du es ausprobieren willst.',
      },
      picture: { en: 'All four devices stay with the old program, and one is tied to Rubylight as well.', de: 'Alle Geräte bleiben am alten Programm, eines hängt zusätzlich an Rubylight.' },
    },
  ] satisfies { id: string; name: Text; text: Text; picture: Text }[],
  old: { en: 'the old program', de: 'das alte Programm' },
  more: { text: { en: 'Both ways, step by step', de: 'Beide Wege Schritt für Schritt (Englisch)' }, guide: 'getting-started', anchor: 'coming-from-another-host' } satisfies Way,
  after: [
    {
      title: { en: 'Moonlight keeps working', de: 'Moonlight funktioniert weiter' },
      text: {
        en: 'With Rubylight it gets the games of your launchers in one list, a menu over the running game and, on Windows 11, a screen that fits your device exactly.',
        de: 'Mit Rubylight bekommt es die Spiele deiner Launcher in einer Liste, ein Menü über dem laufenden Spiel und unter Windows 11 einen Bildschirm, der genau zu deinem Gerät passt.',
      },
    },
    {
      title: { en: 'Nightjar can do more', de: 'Nightjar kann mehr' },
      text: {
        en: '“Continue here” moves a game to another device, a link brings in a friend, and Frame Warp shows a turn of the camera at your screen’s next refresh.',
        de: '„Hier fortsetzen“ holt ein Spiel auf ein anderes Gerät, ein Link holt einen Freund dazu, und Frame Warp zeigt eine Drehung der Kamera schon beim nächsten Bildwechsel.',
      },
    },
  ] satisfies { title: Text; text: Text }[],
}

/** The sentence with one's own card and screen (components/works/Choice.astro). */
export const setup = {
  title: { en: 'Choose your PC and your screen.', de: 'Wähl deinen PC und deinen Bildschirm.' },
  more: { en: 'All cards and devices', de: 'Alle Karten und Geräte' },
} satisfies Record<string, Text>

export const maker = {
  title: { en: 'Who makes this', de: 'Wer das macht' },
  lead: {
    en: 'RamazanKara makes both apps, together with everybody who sends code, reports and translations.',
    de: 'RamazanKara macht beide Apps, zusammen mit allen, die Code, Fehlerberichte und Übersetzungen schicken.',
  },
  points: [
    {
      title: { en: 'You can read all of it', de: 'Du kannst alles nachlesen' },
      text: { en: 'The source code is public under the GPL-3.0, and GitHub builds every release from it.', de: 'Der Quellcode ist öffentlich und steht unter der GPL-3.0. GitHub baut daraus jede Version.' },
      more: { en: 'Source code', de: 'Quellcode' },
      to: 'source',
    },
    {
      title: { en: 'It builds on the work of others', de: 'Es baut auf der Arbeit anderer auf' },
      text: { en: 'Rubylight began as a fork of Vibepollo, Nightjar as a fork of Moonlight Android.', de: 'Rubylight begann als Fork von Vibepollo, Nightjar als Fork von Moonlight Android.' },
      more: { en: 'Everyone who helped', de: 'Alle, die geholfen haben' },
      to: 'credits',
    },
    {
      title: { en: 'It stays between you and your PC', de: 'Es bleibt zwischen dir und deinem PC' },
      text: { en: 'No sign-up, no ads, no tracking. Your games go straight from your PC to your device.', de: 'Keine Registrierung, keine Werbung, kein Tracking. Deine Spiele gehen direkt von deinem PC auf dein Gerät.' },
      more: { en: 'Privacy', de: 'Datenschutz' },
      to: 'privacy',
    },
    {
      title: { en: 'It’s tested on real devices', de: 'Es wird auf echten Geräten getestet' },
      text: { en: 'One page lists the cards, handhelds and TVs, and everything that was tried on them.', de: 'Eine Seite nennt die Karten, Handhelds und Fernseher und alles, was darauf ausprobiert wurde.' },
      more: { en: 'Hardware', de: 'Hardware (Englisch)' },
      to: 'hardware',
    },
  ] satisfies { title: Text; text: Text; more: Text; to: 'source' | 'credits' | 'privacy' | 'hardware' }[],
}

export const questions = {
  title: { en: 'Questions', de: 'Fragen' },
  list: [
    {
      ask: { en: 'What is the difference between Rubylight and Nightjar?', de: 'Was ist der Unterschied zwischen Rubylight und Nightjar?' },
      say: {
        en: 'Rubylight is the program on your Windows PC. It runs in the background and streams your games. Nightjar is the app on the TV, phone, handheld or computer you play on. They are made for each other, and each one also works with others: Rubylight with Moonlight, Nightjar with Sunshine, Apollo or Vibepollo.',
        de: 'Rubylight ist das Programm auf deinem Windows-PC. Es läuft im Hintergrund und streamt deine Spiele. Nightjar ist die App auf dem Fernseher, Handy, Handheld oder Computer, auf dem du spielst. Die beiden sind füreinander gemacht und verstehen sich auch mit anderen: Rubylight mit Moonlight, Nightjar mit Sunshine, Apollo oder Vibepollo.',
      },
    },
    {
      ask: { en: 'Which games work?', de: 'Welche Spiele laufen damit?' },
      say: {
        en: 'Whatever runs on your PC: games from Steam, Epic Games, GOG, Xbox, EA app, Ubisoft Connect, Battle.net and the Microsoft Store, emulators with your ROMs, and every other program. You can also stream the whole desktop.',
        de: 'Alles, was auf deinem PC läuft: Spiele von Steam, Epic Games, GOG, Xbox, EA app, Ubisoft Connect, Battle.net und aus dem Microsoft Store, Emulatoren mit deinen ROMs und jedes andere Programm. Du kannst auch den ganzen Desktop streamen.',
      },
      more: { text: { en: 'Your library', de: 'Deine Bibliothek' }, route: 'features', anchor: 'games' },
    },
    {
      ask: { en: 'What does it cost?', de: 'Was kostet es?' },
      say: {
        en: 'Nothing. Both programs are free and open source, without ads and without a sign-up. On Google Play, Nightjar costs a little and updates automatically; the same app is free on GitHub.',
        de: 'Nichts. Beide Programme sind kostenlos und quelloffen, ohne Werbung und ohne Registrierung. Bei Google Play kostet Nightjar ein wenig und aktualisiert sich von selbst; dieselbe App ist auf GitHub kostenlos.',
      },
      more: { text: { en: 'All downloads', de: 'Alle Downloads' }, route: 'download' },
    },
    {
      ask: { en: 'Does it work with my graphics card?', de: 'Geht es mit meiner Grafikkarte?' },
      say: {
        en: 'With Radeon, GeForce and Intel graphics. Rubylight uses the video chip that is built into the card: AMF on Radeon, NVENC on NVIDIA and Quick Sync on Intel. In the sentence above, choose yours and see what it can do.',
        de: 'Mit Radeon, GeForce und Intel-Grafik. Rubylight nutzt den Videochip, der in der Karte steckt: AMF bei Radeon, NVENC bei NVIDIA und Quick Sync bei Intel. Wähl deine oben im Satz aus und sieh, was sie kann.',
      },
      more: { text: { en: 'Every card', de: 'Alle Karten' }, route: 'works' },
    },
    {
      ask: { en: 'Does it work with my TV?', de: 'Geht es mit meinem Fernseher?' },
      say: {
        en: 'Google TV, Android TV and Fire TV with Fire OS get Nightjar for free through the Downloader app. LG TVs from 2018 or later get it through LG’s developer mode. On an Apple TV, you play with Moonlight from the App Store, or with Nightjar as a file you install yourself, and on a Samsung TV right in the browser. Then pair a controller with the TV, and off you go.',
        de: 'Google TV, Android TV und Fire TV mit Fire OS bekommen Nightjar kostenlos über die App Downloader. LG-Fernseher ab 2018 bekommen es über den Entwicklermodus von LG. Auf dem Apple TV spielst du mit Moonlight aus dem App Store oder mit Nightjar als Datei, die du selbst installierst, und auf einem Samsung-Fernseher direkt im Browser. Dann noch einen Controller mit dem Fernseher koppeln, und los geht es.',
      },
      more: { text: { en: 'Every TV, step by step', de: 'Alle Fernseher, Schritt für Schritt' }, route: 'works' },
    },
    {
      ask: { en: 'How much delay is there?', de: 'Wie groß ist die Verzögerung?' },
      say: {
        en: `In our test from October 2026, a picture took ${said(ready).en} from the PC to a handheld, over very good Wi-Fi. After that the screen shows it at its next refresh, and Rubylight times its pictures for exactly that. A network cable on the PC and game mode on the TV help most.`,
        de: `In unserem Test vom Oktober 2026 brauchte ein Bild ${said(ready).de} vom PC bis zu einem Handheld, über sehr gutes WLAN. Danach zeigt es der Bildschirm beim nächsten Bildwechsel, und genau darauf stimmt Rubylight seine Bilder ab. Am meisten helfen ein Netzwerkkabel am PC und der Spielemodus am Fernseher.`,
      },
      more: { text: { en: 'Feel what a delay is like', de: 'Spür, wie sich Verzögerung anfühlt' }, route: 'play' },
    },
    {
      ask: { en: 'Is it safe to install?', de: 'Kann ich es bedenkenlos installieren?' },
      say: {
        en: 'Yes. The source code is public, GitHub builds every release from it, and the installer is signed by Open Source Developer Ramazan Kara. Setup tells you beforehand what it adds: a service, a firewall rule, a virtual display and a virtual controller. The uninstaller can take all of that away again.',
        de: 'Ja. Der Quellcode ist öffentlich, GitHub baut daraus jede Version, und das Setup ist mit dem Namen „Open Source Developer Ramazan Kara“ signiert. Es sagt dir vorher, was dazukommt: ein Dienst, eine Firewallregel, ein virtuelles Display und ein virtueller Controller. Beim Deinstallieren kann all das wieder verschwinden.',
      },
      more: { text: { en: 'What happens on your PC', de: 'Was auf deinem PC passiert' }, route: 'pc' },
    },
    {
      ask: { en: 'Do I need the internet?', de: 'Brauche ich Internet?' },
      say: {
        en: 'At home the game goes straight from your PC to your device, over your own network. Away from home, “Play over the internet” finds a direct, encrypted way to your PC, and Tailscale and other VPNs work as well.',
        de: 'Zu Hause geht das Spiel direkt vom PC zu deinem Gerät, über dein eigenes Netzwerk. Unterwegs findet „Über das Internet spielen“ einen direkten, verschlüsselten Weg zu deinem PC, und Tailscale und andere VPNs gehen genauso.',
      },
      more: { text: { en: 'Playing away from home', de: 'Unterwegs spielen (Englisch)' }, guide: 'play-anywhere' },
    },
    {
      ask: { en: 'Can someone work on the PC while someone else plays?', de: 'Kann jemand am PC arbeiten, während ein anderer spielt?' },
      say: {
        en: `Yes, it works both ways. Someone plays at the PC, and you work on it from a laptop, on your own Windows desktop; Windows Pro, Education and Enterprise can do that. Or you work at the PC while your child plays on a tablet: leave the monitors on and choose the controller type “Xbox 360 (works without focus)” for the tablet, new in ${checked.version}. Its controller then stays with the game, whichever window is in front.`,
        de: `Ja, in beide Richtungen. Jemand spielt am PC, und du arbeitest vom Laptop aus darauf, in einem eigenen Windows-Desktop; das können Windows Pro, Education und Enterprise. Oder du arbeitest am PC, und dein Kind spielt auf dem Tablet: Lass die Monitore an und wähl für das Tablet den Controllertyp „Xbox 360 (funktioniert ohne Fokus)“, neu in ${checked.version}. Damit bleibt sein Controller beim Spiel, egal welches Fenster vorn ist.`,
      },
      more: { text: { en: 'Pick the way that fits', de: 'Den passenden Weg finden (Englisch)' }, guide: 'play-together' },
    },
    {
      ask: { en: 'Can each of us use our own Steam account?', de: 'Kann jeder sein eigenes Steam-Konto benutzen?' },
      say: {
        en: `Yes, that is new in ${checked.version}. Choose a Steam account for each device, and its Steam games start signed in with it. When the stream is over, Steam goes back to the account from before.`,
        de: `Ja, das ist neu in ${checked.version}. Wähl für jedes Gerät ein Steam-Konto, und seine Steam-Spiele starten damit. Nach dem Stream meldet sich Steam wieder mit dem Konto von vorher an.`,
      },
      more: { text: { en: 'Steam accounts in detail', de: 'Steam-Konten im Einzelnen (Englisch)' }, guide: 'configuration', anchor: 'steam-account-per-device' },
    },
    {
      ask: { en: 'Which languages does it speak?', de: 'Spricht es Deutsch?' },
      say: {
        en: 'Nightjar speaks 15 languages, and so does Rubylight’s settings page.',
        de: 'Ja. Nightjar und die Einstellungsseite von Rubylight sprechen Deutsch und 14 weitere Sprachen.',
      },
    },
    {
      ask: { en: 'I use Steam Link. Why would I switch?', de: 'Ich nutze Steam Link. Warum sollte ich wechseln?' },
      say: {
        en: 'You get the games from Epic, GOG, Xbox and your other launchers in one list with the ones from Steam. A game moves with you from the TV to the handheld, and on Windows 11 the PC gives you a screen in your device’s own resolution. Both can stay installed, so just try it next to Steam Link.',
        de: 'Du bekommst die Spiele von Epic, GOG, Xbox und deinen anderen Launchern in einer Liste mit denen von Steam. Ein Spiel zieht mit dir vom Fernseher auf den Handheld um, und unter Windows 11 legt der PC einen Bildschirm in der Auflösung deines Geräts an. Beides kann installiert bleiben, also probier es einfach neben Steam Link aus.',
      },
    },
  ] satisfies { ask: Text; say: Text; more?: Way }[],
}

export const morning = {
  title: { en: 'Start with the PC.', de: 'Fang mit dem PC an.' },
  lead: {
    en: 'Install Rubylight on the PC with your games, then Nightjar on the device you want to play on.',
    de: 'Installiere Rubylight auf dem PC mit deinen Spielen und danach Nightjar auf dem Gerät, auf dem du spielen willst.',
  },
  label: {
    en: 'The same house in the morning. Every screen is off, all rooms are white paper, and the cat sleeps on the back of the sofa.',
    de: 'Dasselbe Haus am Morgen. Alle Bildschirme sind aus, alle Zimmer sind aus weißem Papier, und die Katze schläft auf der Sofalehne.',
  },
  signed: { en: 'signed', de: 'signiert' },
} satisfies Record<string, Text>
