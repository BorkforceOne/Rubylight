/** The home page's words. They say what one gets; how to set it up stands in the guides behind the links. Every line has
 *  to be true as it stands: docs/, client/docs/ and data/features.ts are the sources. */

import * as measured from '../../data/one.ts'
import { said } from '../../data/one.ts'
import type { Text } from '../../data/text.ts'
import type { Route } from '../../i18n/routes.ts'

interface StopText {
  /** The section's anchor, the same in both languages. */
  id: string
  /** Its place in the journey; see engine/places.ts. */
  stop: number
  title: Text
  text: Text
  points: Text[]
  more: { text: Text; guide?: string; route?: Route }
}

export const meta = {
  title: { en: 'Rubylight: stream PC games to your TV, phone or handheld', de: 'Rubylight: PC-Spiele auf Fernseher und Handy streamen' },
  description: {
    en: 'Play your PC games on the TV, phone, Steam Deck or laptop, in up to 8K and HDR. Move a game from room to room, or bring in a friend. Free and open source.',
    de: 'Spiel deine PC-Spiele auf TV, Handy, Steam Deck oder Laptop, in bis zu 8K und HDR. Wechsle mitten im Spiel das Gerät, hol Freunde dazu. Kostenlos, quelloffen.',
  },
} satisfies Record<string, Text>

export const hero = {
  /** Its two halves: the line breaks between them wherever there is room for that. */
  title: { en: ['Play your PC games', 'in any room.'], de: ['Deine PC-Spiele', 'in jedem Zimmer.'] },
  lead: {
    en: 'Rubylight streams them from your Windows PC. Nightjar shows them on your TV, phone, handheld or laptop, and the game moves along when you do.',
    de: 'Rubylight streamt sie von deinem Windows-PC. Nightjar zeigt sie auf Fernseher, Handy, Handheld oder Laptop, und das Spiel zieht mit dir um.',
  },
  pc: { en: 'Download for Windows', de: 'Für Windows herunterladen' },
  nightjar: { en: 'Get Nightjar', de: 'Nightjar holen' },
  share: { en: 'Send to my PC', de: 'An meinen PC senden' },
  shared: { en: 'Open this on the PC with your games: rubylight.de/pc', de: 'Auf dem PC mit deinen Spielen öffnen: rubylight.de/pc' },
  facts: {
    en: ['Up to 8K, in HDR', 'Up to 500 fps, with VRR', 'Your launchers, one library', 'Friends join with a link', 'Works with Moonlight', 'Free and open source'],
    de: ['Bis zu 8K, in HDR', 'Bis zu 500 fps, mit VRR', 'Deine Launcher, eine Bibliothek', 'Freunde kommen per Link dazu', 'Läuft mit Moonlight', 'Kostenlos und quelloffen'],
  },
  switching: { en: 'On Sunshine, Apollo or Vibepollo? Your devices stay paired.', de: 'Du nutzt Sunshine, Apollo oder Vibepollo? Deine Geräte bleiben gekoppelt.' },
}

export const stage = {
  label: {
    en: 'A house folded from white paper at night, cut open toward you. A small racing game runs on one of its screens and lights the room.',
    de: 'Ein aus weißem Papier gefaltetes Haus bei Nacht, zu dir hin offen. Auf einem der Bildschirme läuft ein kleines Rennspiel und beleuchtet das Zimmer.',
  },
  drive: { en: 'Take the wheel', de: 'Selbst fahren' },
  done: { en: 'Get up', de: 'Aufstehen' },
  keys: { en: 'Arrow keys or a controller. Esc goes back.', de: 'Pfeiltasten oder Controller. Mit Esc geht es zurück.' },
  touch: { en: 'Hold and slide to steer.', de: 'Zum Lenken halten und schieben.' },
  pause: { en: 'Pause all motion', de: 'Bewegung anhalten' },
  go: { en: 'Resume motion', de: 'Bewegung fortsetzen' },
  note: { en: 'This little game runs right here, in your browser.', de: 'Dieses kleine Spiel läuft direkt hier, in deinem Browser.' },
} satisfies Record<string, Text>

/** The whole house: a sentence whose parts lead to the rooms and, pointed at, light the screen there. */
export const rooms = {
  title: { en: 'One PC. Every screen you own.', de: 'Ein PC. Jeder Bildschirm, den du hast.' },
  sentence: [
    { text: { en: 'Play ', de: 'Spiel ' } },
    { text: { en: 'on the TV', de: 'am Fernseher' }, leads: 'sofa', lights: 'tv' },
    { text: { en: ' from the sofa and ', de: ' vom Sofa aus und ' } },
    { text: { en: 'on a handheld', de: 'auf dem Handheld' }, leads: 'bed', lights: 'handheld' },
    { text: { en: ' in bed. Work ', de: ' im Bett. Arbeite ' } },
    { text: { en: 'on the laptop', de: 'am Laptop' }, leads: 'kitchen-table', lights: 'laptop' },
    { text: { en: ' while someone else plays. Let ', de: ', während jemand anders spielt. Lass ' } },
    { text: { en: 'a friend', de: 'einen Freund' }, leads: 'friend', lights: 'friend' },
    { text: { en: ' join in, or keep playing ', de: ' mitspielen, oder spiel ' } },
    { text: { en: 'on the train', de: 'im Zug' }, leads: 'train', lights: 'train' },
    { text: { en: '.', de: ' weiter.' } },
  ] as { text: Text; leads?: string; lights?: 'tv' | 'handheld' | 'laptop' | 'friend' | 'train' }[],
  systems: {
    en: 'Nightjar runs on Android, Windows, macOS, Linux, iPhone, iPad, Apple TV and LG TVs. On an Xbox, a Samsung TV and many other screens, you play with Moonlight or in the browser.',
    de: 'Nightjar läuft auf Android, Windows, macOS, Linux, iPhone, iPad, Apple TV und LG-Fernsehern. Auf einer Xbox, einem Samsung-Fernseher und vielen anderen Bildschirmen spielst du mit Moonlight oder im Browser.',
  },
  more: { en: 'All devices', de: 'Alle Geräte' },
}

export const places = {
  title: { en: 'The PC stays put. The game comes along.', de: 'Der PC bleibt stehen. Das Spiel kommt mit.' },
} satisfies Record<string, Text>

export const stops: StopText[] = [
  {
    id: 'sofa',
    stop: 2,
    title: { en: 'On the sofa, on the TV', de: 'Auf dem Sofa, am Fernseher' },
    text: {
      en: 'The PC stays in its own room and does the work. The picture comes to the TV, and you play with the controller in your hands.',
      de: 'Der PC bleibt in seinem Zimmer und macht die Arbeit. Das Bild kommt auf den Fernseher, und du spielst mit dem Controller in der Hand.',
    },
    points: [
      { en: '4K, 120 fps and Dolby Vision', de: '4K, 120 fps und Dolby Vision' },
      { en: 'Surround sound up to 7.1.4', de: 'Surround-Ton bis 7.1.4' },
      { en: 'One press wakes the PC and starts your game', de: 'Ein Knopfdruck weckt den PC und startet dein Spiel' },
    ],
    more: { text: { en: 'Find your TV', de: 'Deinen Fernseher finden' }, route: 'works' },
  },
  {
    id: 'bed',
    stop: 3,
    title: { en: 'In bed, on a handheld', de: 'Im Bett, auf dem Handheld' },
    text: {
      en: 'Press “Continue here” on the handheld, and about two seconds later you’re right back where you left off. The game keeps running on the PC the whole time.',
      de: 'Drück auf dem Handheld „Hier fortsetzen“, und etwa zwei Sekunden später bist du wieder mittendrin. Auf dem PC läuft das Spiel die ganze Zeit weiter.',
    },
    points: [
      { en: 'On Windows 11, a picture that fills the whole screen', de: 'Unter Windows 11 ein Bild, das den ganzen Bildschirm füllt' },
      { en: 'Gyro and back buttons work in the game', de: 'Gyro und Rücktasten funktionieren im Spiel' },
      { en: 'Stop mid-fight, pick it up after dinner', de: 'Mitten im Kampf anhalten, nach dem Essen weiterspielen' },
    ],
    more: { text: { en: 'Moving a game to another device', de: 'Ein Spiel auf ein anderes Gerät holen (Englisch)' }, guide: 'play-together' },
  },
  {
    id: 'kitchen-table',
    stop: 5,
    title: { en: 'One PC, two people', de: 'Ein PC, zwei Leute' },
    text: {
      en: 'Someone plays at the PC. You sit at the kitchen table with your laptop and work on the same PC, on your own Windows desktop.',
      de: 'Jemand spielt am PC. Du sitzt mit dem Laptop am Küchentisch und arbeitest auf demselben PC, in einem eigenen Windows-Desktop.',
    },
    points: [
      { en: 'Programs in separate windows, or the whole desktop', de: 'Programme als einzelne Fenster oder der ganze Desktop' },
      { en: 'Your own keyboard, mouse, clipboard and sound', de: 'Eigene Tastatur, Maus, Zwischenablage und eigener Ton' },
      { en: 'Works with Windows Pro, Education and Enterprise', de: 'Läuft mit Windows Pro, Education und Enterprise' },
    ],
    more: { text: { en: 'Set up Workstation Mode', de: 'Arbeitsstationsmodus einrichten (Englisch)' }, guide: 'workstation-mode' },
  },
  {
    id: 'friend',
    stop: 7,
    title: { en: 'A friend joins in from home', de: 'Ein Freund spielt von zu Hause mit' },
    text: {
      en: 'Send a link. Your friend opens it, you let them in, and you’re in the same game, each with your own controller.',
      de: 'Schick einen Link. Dein Freund öffnet ihn, du lässt ihn rein, und ihr seid im selben Spiel, jeder mit eigenem Controller.',
    },
    points: [
      { en: 'No PIN, and nothing to set up on the router', de: 'Ohne PIN und ohne etwas am Router einzustellen' },
      { en: 'Up to four friends can join in their browser', de: 'Bis zu vier Freunde können im Browser mitspielen' },
      { en: 'In many split-screen games, everybody gets a whole screen', de: 'In vielen Splitscreen-Spielen bekommt jeder einen ganzen Bildschirm' },
    ],
    more: { text: { en: 'Playing with others', de: 'Mit anderen spielen (Englisch)' }, guide: 'multiclient' },
  },
  {
    id: 'train',
    stop: 8,
    title: { en: 'On the train, with your PC at home', de: 'Im Zug, und der PC bleibt zu Hause' },
    text: {
      en: 'The game runs on your PC at home and shows on your phone. In a tunnel the connection drops. When it’s back, so are you: in the same game.',
      de: 'Das Spiel läuft zu Hause auf deinem PC und erscheint auf deinem Handy. Im Tunnel reißt die Verbindung ab. Ist sie wieder da, bist du es auch: im selben Spiel.',
    },
    points: [
      { en: 'Straight to your PC, without a VPN', de: 'Direkt zu deinem PC, ohne VPN' },
      { en: 'Lost packets are replaced on the spot', de: 'Verlorene Pakete werden sofort ersetzt' },
      { en: 'The picture adapts to your connection', de: 'Das Bild passt sich deiner Verbindung an' },
    ],
    more: { text: { en: 'Playing away from home', de: 'Unterwegs spielen (Englisch)' }, guide: 'play-anywhere' },
  },
]

/** What happens to one picture. The times come from data/one.ts; the sentences around them name the measurement. */
export interface Moment {
  /** Milliseconds after the PC has taken the picture. */
  at: number
  title: Text
  text: Text
  /** What the numbers were measured with stands here. */
  method?: true
  /** The moment a visitor can lose a packet at. It has no time of its own. */
  lose?: true
}

export const one = {
  title: { en: 'What happens to one picture', de: 'Was mit einem einzelnen Bild passiert' },
  lead: {
    en: 'The game is frozen now. Scroll to let time pass: from one knot to the next is one millisecond.',
    de: 'Jetzt steht das Spiel still. Scroll, damit die Zeit vergeht: Von Knoten zu Knoten ist es eine Millisekunde.',
  },
  moments: [
    {
      at: 0,
      title: { en: 'The PC takes the picture', de: 'Der PC nimmt das Bild auf' },
      text: {
        en: 'Unfolded, it is 6.2 MB. Your graphics card folds it down to about 83 KB, 60 times a second.',
        de: 'Ungefaltet ist es 6,2 MB groß. Deine Grafikkarte faltet es auf etwa 83 KB zusammen, 60 Mal pro Sekunde.',
      },
    },
    {
      at: measured.fold,
      title: { en: 'It’s on its way', de: 'Es ist unterwegs' },
      text: {
        en: `It travels in many small packets, with 20% spares behind them. By now the last one is out. Over very good Wi-Fi, the whole picture had arrived ${said(measured.fly).en} later.`,
        de: `Es reist in vielen kleinen Paketen, dahinter 20 % Ersatz. Jetzt ist auch das letzte draußen. Über sehr gutes WLAN war das ganze Bild ${said(measured.fly).de} später da.`,
      },
    },
    {
      at: measured.fold + measured.fly,
      title: { en: 'Nightjar opens it', de: 'Nightjar faltet es auf' },
      text: {
        en: `It puts the packets back together, and the handheld’s video chip opens the picture. Another ${said(measured.open).en}.`,
        de: `Es setzt die Pakete zusammen, und der Videochip des Handhelds öffnet das Bild. Noch einmal ${said(measured.open).de}.`,
      },
    },
    {
      at: measured.ready,
      method: true,
      title: { en: 'Ready for the screen', de: 'Bereit für den Bildschirm' },
      text: {
        en: `${said(measured.ready).en} from the PC to the handheld. Now the screen shows it at its next refresh, and Rubylight times its pictures so that they arrive just before one.`,
        de: `${said(measured.ready).de} vom PC bis zum Handheld. Der Bildschirm zeigt es beim nächsten Bildwechsel, und Rubylight schickt seine Bilder so los, dass sie kurz vor einem ankommen.`,
      },
    },
    {
      at: 10,
      lose: true,
      title: { en: 'When a packet gets lost', de: 'Wenn ein Paket verloren geht' },
      text: {
        en: `One of the spares takes its place. We dropped 1 packet in 100 on purpose: ${measured.rebuilt.toLocaleString('en')} were rebuilt in 75 seconds, and every picture was shown.`,
        de: `Dann springt ein Ersatzpaket ein. Wir haben absichtlich eins von 100 Paketen verworfen: ${measured.rebuilt.toLocaleString('de')} wurden in 75 Sekunden wiederhergestellt, und jedes Bild wurde gezeigt.`,
      },
    },
    {
      at: measured.next,
      title: { en: 'The PC takes the next picture', de: 'Der PC nimmt das nächste Bild auf' },
      text: {
        en: `At 60 frames per second, a new one follows every ${said(measured.next).en}. The first one has been open for a while by now.`,
        de: `Bei 60 Bildern pro Sekunde kommt alle ${said(measured.next).de} ein neues. Das erste ist da schon eine Weile offen.`,
      },
    },
  ] satisfies Moment[],
  measured: { en: 'Measured in October 2026 with a test build of version 3.0.', de: 'Gemessen im Oktober 2026 mit einer Testversion von 3.0.' },
  how: { en: 'How we measured', de: 'So haben wir gemessen' },
  method: {
    en: 'October 23, 2026: Radeon RX 7900 XT, Retroid Pocket 6, very good Wi-Fi, 1080p at 60 frames per second, HEVC at 40 Mbps. The times are medians of four runs of 75 seconds, so the steps don’t add up exactly. That build sent a picture’s packets almost all at once; today Rubylight spreads them out on Wi-Fi so that fewer get lost, and that takes a few milliseconds longer. In a separate test on the same handheld, it took 18 to 20 ms from arriving to being shown.',
    de: '23. Oktober 2026: Radeon RX 7900 XT, Retroid Pocket 6, sehr gutes WLAN, 1080p mit 60 Bildern pro Sekunde, HEVC mit 40 Mbit/s. Die Zeiten sind Mediane aus vier Läufen von je 75 Sekunden, deshalb geht die Summe der Schritte nicht genau auf. Diese Version schickte die Pakete eines Bildes fast alle auf einmal; heute verteilt Rubylight sie im WLAN, damit weniger verloren gehen, und das dauert ein paar Millisekunden länger. In einem getrennten Test auf demselben Handheld dauerte es vom Ankommen bis zur Anzeige 18 bis 20 ms.',
  },
  more: { en: 'What the numbers mean', de: 'Was die Zahlen bedeuten (Englisch)' },
  lose: { en: 'Lose a packet', de: 'Ein Paket verlieren' },
  /** What one sees then, beside the clock. */
  tells: {
    lost: { en: 'One packet is lost.', de: 'Ein Paket geht verloren.' },
    helped: { en: 'A spare takes its place.', de: 'Ein Ersatzpaket springt ein.' },
    whole: { en: 'The picture is complete.', de: 'Das Bild ist vollständig.' },
  },
  said,
}
