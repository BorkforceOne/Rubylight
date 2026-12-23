/** The words of /play/. The page says what one feels, never how fast Rubylight is: nothing here is a stream. */

import type { Text } from '@/data/text.ts'

export const meta = {
  title: { en: 'Take the wheel: a racing game in your browser', de: 'Selbst fahren: ein Rennspiel in deinem Browser' },
  description: {
    en: 'Race along the coast right in your browser, with keys, touch or your controller. Look around with Frame Warp, and find out how small a delay you can feel.',
    de: 'Fahr direkt im Browser an der Küste entlang, mit Tasten, Finger oder Controller. Schau dich mit Frame Warp um, und teste, wie kleine Verzögerungen du spürst.',
  },
}

export const head = {
  title: { en: 'Take the wheel', de: 'Selbst fahren' },
  lead: {
    en: 'A small race along the coast, right in your browser. Drive it, look around with Frame Warp, and find out how small a delay you can feel.',
    de: 'Ein kleines Rennen an der Küste, direkt in deinem Browser. Fahr los, schau dich mit Frame Warp um, und teste, wie kleine Verzögerungen du spürst.',
  },
  start: { en: 'Start driving', de: 'Losfahren' },
  stop: { en: 'Get out', de: 'Aussteigen' },
  keys: { en: 'Arrow keys or a controller. Esc gets you out.', de: 'Pfeiltasten oder Controller. Mit Esc steigst du aus.' },
  touch: { en: 'Hold the picture and move your finger left or right.', de: 'Halte das Bild gedrückt und bewege den Finger nach links oder rechts.' },
  picture: { en: 'A road along the coast at sunset, seen from behind a car', de: 'Blick von hinten auf ein Auto, das bei Sonnenuntergang eine Küstenstraße entlangfährt' },
  /** What the page says when there is no game: this browser can't draw it, or it only didn't arrive this time. */
  trouble: {
    never: { en: 'Your browser can’t draw this game. It needs WebGL 2.', de: 'Dein Browser kann dieses Spiel nicht zeichnen. Es braucht WebGL 2.' },
    now: { en: 'The game didn’t load. Try again.', de: 'Das Spiel wurde nicht geladen. Versuch es noch einmal.' },
  },
  scriptless: { en: 'The game needs JavaScript.', de: 'Das Spiel braucht JavaScript.' },
  full: { en: 'Fill the screen', de: 'Ganzer Bildschirm' },
  small: { en: 'Back to the page', de: 'Zurück zur Seite' },
}

export const score = {
  speed: { en: 'km/h', de: 'km/h' },
  passed: { en: 'passed in a row', de: 'in Folge überholt' },
  best: { en: 'best', de: 'Bestwert' },
}

export const panel = {
  title: { en: 'What do you want to try?', de: 'Was willst du ausprobieren?' },
  modes: [
    { id: 'drive', name: { en: 'Drive', de: 'Fahren' } },
    { id: 'warp', name: { en: 'Frame Warp', de: 'Frame Warp' } },
    { id: 'delay', name: { en: 'Delay', de: 'Verzögerung' } },
    { id: 'blind', name: { en: 'Blind test', de: 'Blindtest' } },
  ] satisfies { id: string; name: Text }[],
  drive: { en: 'Pass as many as you can without touching them.', de: 'Überhole so viele, wie du kannst, ohne sie zu berühren.' },
  controls: [
    { does: { en: 'Steer', de: 'Lenken' }, keys: { en: ['←', '→'], de: ['←', '→'] }, pad: { en: 'left stick', de: 'linker Stick' } },
    { does: { en: 'Faster', de: 'Schneller' }, keys: { en: ['↑'], de: ['↑'] }, pad: { en: 'right trigger', de: 'rechter Trigger' } },
    { does: { en: 'Brake', de: 'Bremsen' }, keys: { en: ['↓'], de: ['↓'] }, pad: { en: 'left trigger', de: 'linker Trigger' } },
  ] satisfies { does: Text; keys: Record<'en' | 'de', string[]>; pad: Text }[],
  delay: {
    label: { en: 'Added delay', de: 'Zusätzliche Verzögerung' },
    unit: { en: 'milliseconds', de: 'Millisekunden' },
    none: { en: 'Nothing added: the game as your browser runs it. Move the slider while you drive.', de: 'Nichts dazu: das Spiel, wie es in deinem Browser läuft. Zieh am Regler, während du fährst.' },
    /** {ms} and {frames} are filled in. */
    some: { en: 'The car does what you did {ms} ms ago. At 60 Hz, that is {frames} frames late.', de: 'Das Auto macht, was du vor {ms} ms getan hast. Bei 60 Hz sind das {frames} Bilder Verzögerung.' },
    one: { en: 'The car does what you did {ms} ms ago. At 60 Hz, that is about one frame late.', de: 'Das Auto macht, was du vor {ms} ms getan hast. Bei 60 Hz ist das etwa ein Bild Verzögerung.' },
    hands: { en: 'your hands', de: 'deine Hände' },
    car: { en: 'the car', de: 'das Auto' },
  },
  blind: {
    intro: { en: 'How small a delay can you feel? A and B drive the same, but one of them responds late. Switch as often as you like, then say which one. It gets harder.', de: 'Wie kleine Verzögerungen spürst du? A und B fahren gleich, aber eins von beiden reagiert verzögert. Wechsle, so oft du willst, und sag dann, welches. Es wird schwerer.' },
    start: { en: 'Start the test', de: 'Test starten' },
    /** {n} is filled in. */
    question: { en: 'Question {n}: which one responds late?', de: 'Frage {n}: Welches reagiert verzögert?' },
    drive: { en: 'Now driving', de: 'Du fährst' },
    pick: { en: { a: 'A is late', b: 'B is late' }, de: { a: 'A ist verzögert', b: 'B ist verzögert' } },
    keys: { en: 'The keys 1 and 2 switch too.', de: 'Wechseln geht auch mit den Tasten 1 und 2.' },
    right: { en: 'Right. The next delay is smaller.', de: 'Richtig. Die nächste Verzögerung ist kleiner.' },
    again: { en: 'Right. Once more, to be sure.', de: 'Richtig. Noch einmal, zur Sicherheit.' },
    wrong: { en: 'No, it was the other one. One mistake is free.', de: 'Nein, es war das andere. Einen Fehler hast du frei.' },
    /** {felt} and {missed} are filled in. */
    result: { en: 'You notice {felt} ms.', de: 'Du bemerkst {felt} ms.' },
    limit: { en: 'At {missed} ms, both felt the same to you.', de: 'Bei {missed} ms fühlten sich beide gleich an.' },
    all: { en: 'That was the smallest one, a single frame at 60 Hz.', de: 'Das war die kleinste, ein einziges Bild bei 60 Hz.' },
    none: { en: 'Even {missed} ms feels fine to you.', de: 'Selbst {missed} ms stören dich nicht.' },
    luck: { en: 'Try it again on another screen.', de: 'Probier es auch mal an einem anderen Bildschirm.' },
    scale: { en: 'The delays of the test, from large to small', de: 'Die Verzögerungen des Tests, von groß nach klein' },
    redo: { en: 'Again', de: 'Noch einmal' },
    share: { en: 'Challenge a friend', de: 'Freunde herausfordern' },
    /** What goes out through the share sheet. */
    message: { en: 'I notice a delay of {felt} ms. And you?', de: 'Ich bemerke eine Verzögerung von {felt} ms. Und du?' },
    copied: { en: 'Copied', de: 'Kopiert' },
  },
  warp: {
    intro: { en: 'The car drives itself, you look around.', de: 'Das Auto fährt von selbst, du schaust dich um.' },
    keys: { en: 'Move the mouse left and right, or click the picture and use\u00a0←\u00a0→.', de: 'Bewege die Maus nach links und rechts, oder klick ins Bild und nimm\u00a0←\u00a0→.' },
    touch: { en: 'Drag the picture left and right.', de: 'Zieh das Bild nach links und rechts.' },
    ways: [
      { id: 'off', name: { en: 'Without', de: 'Ohne' } },
      { id: 'half', name: { en: 'Side by side', de: 'Nebeneinander' } },
      { id: 'on', name: { en: 'With', de: 'Mit' } },
    ] satisfies { id: string; name: Text }[],
    choose: { en: 'Frame Warp', de: 'Frame Warp' },
    without: { en: 'Without', de: 'Ohne' },
    with: { en: 'With Frame Warp', de: 'Mit Frame Warp' },
  },
}

export const more = [
  {
    title: { en: 'What Frame Warp does', de: 'Was Frame Warp macht' },
    text: {
      en: 'When you turn the camera in a streamed game, the new view comes from the PC. Frame Warp turns the picture you already have, on your device’s very next refresh, so the view follows your hand right away. It fills in the narrow strip at the edge until the PC’s next picture is there. With Rubylight on the PC, you turn it on in Nightjar’s settings under Video.',
      de: 'Drehst du in einem gestreamten Spiel die Kamera, kommt die neue Ansicht vom PC. Frame Warp dreht das Bild, das schon da ist, gleich beim nächsten Bildwechsel deines Geräts, und die Ansicht folgt sofort deiner Hand. Den schmalen Streifen am Rand füllt es auf, bis das nächste Bild vom PC da ist. Mit Rubylight auf dem PC schaltest du es in Nightjar unter „Video“ ein.',
    },
    link: { text: { en: 'How it works', de: 'Wie es funktioniert (Englisch)' }, to: 'warp' },
  },
  {
    title: { en: 'How a picture gets to you', de: 'Wie ein Bild zu dir kommt' },
    text: {
      en: 'Your graphics card packs each picture, the network carries it, and your device unpacks and shows it. On the front page you can follow a single one and see how long each step takes. The game on this page runs entirely in your browser: any delay you feel in it is the one you add yourself.',
      de: 'Deine Grafikkarte verpackt jedes Bild, das Netzwerk trägt es, und dein Gerät packt es aus und zeigt es. Auf der Startseite kannst du ein einzelnes begleiten und siehst, wie lange jeder Schritt dauert. Das Spiel auf dieser Seite läuft ganz in deinem Browser: Die Verzögerung darin stellst du selbst ein.',
    },
    link: { text: { en: 'Follow one picture', de: 'Ein Bild begleiten' }, to: 'one' },
  },
  {
    title: { en: 'What this game is', de: 'Was das für ein Spiel ist' },
    text: {
      en: 'It was written for this website and is as open as everything else here. It runs on your graphics chip and sends nothing.',
      de: 'Es wurde für diese Website geschrieben und ist so offen wie alles andere hier. Es läuft auf deinem Grafikchip und schickt nichts weg.',
    },
    link: { text: { en: 'Its source code', de: 'Sein Quellcode' }, to: 'source' },
  },
] satisfies { title: Text; text: Text; link: { text: Text; to: 'one' | 'warp' | 'source' } }[]
