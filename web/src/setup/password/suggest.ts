// The suggested admin password: four short words and a number, easy to read aloud and to type
// once, such as `otter-maple-canyon-ember-417`. It is 31 characters at most, which fit the field
// on a narrow phone.
//
// Each word is one of 256 and the number one of 900, all picked by the browser's own
// cryptographic random generator (`crypto.getRandomValues`), never `Math.random`. That is
// 4 × 8 + log2(900) ≈ 42 bits: about 4 × 10^12 passwords. An attacker can't test them faster than
// the appliance hashes them, since each guess is an Argon2 hash on the appliance (see the core's
// `credentials.rs`), so they can't all be tried in many lifetimes.

/** 256 common, plain English words of 3 to 6 letters, so a suggestion fits a phone's field: one byte picks one. */
const WORDS = [
  'acorn', 'adobe', 'agate', 'alder', 'almond', 'amber', 'anchor', 'apple', 'apron', 'arbor', 'arch', 'arrow', 'aspen', 'atlas', 'attic', 'autumn',
  'badge', 'bagel', 'banjo', 'barley', 'basil', 'basket', 'bay', 'beacon', 'bean', 'beaver', 'bell', 'berry', 'birch', 'bison', 'bloom', 'bobcat',
  'bonnet', 'bread', 'breeze', 'brick', 'bridge', 'brook', 'bucket', 'buckle', 'butter', 'button', 'cabin', 'cactus', 'camel', 'candle', 'canoe', 'canyon',
  'carrot', 'cedar', 'cello', 'chalk', 'cherry', 'chess', 'cider', 'cloud', 'clover', 'coast', 'cobalt', 'comet', 'coral', 'cotton', 'cougar', 'cove',
  'crane', 'crown', 'cumin', 'daisy', 'delta', 'denim', 'desert', 'dew', 'domino', 'dove', 'dragon', 'drum', 'dune', 'eagle', 'easel', 'echo',
  'elbow', 'elk', 'elm', 'ember', 'fable', 'falcon', 'fern', 'ferry', 'fiddle', 'fig', 'finch', 'fjord', 'flame', 'flint', 'flute', 'forest',
  'fossil', 'fox', 'frost', 'galaxy', 'garden', 'garnet', 'gecko', 'geyser', 'ginger', 'globe', 'glove', 'goose', 'grape', 'gravel', 'grove', 'gull',
  'hammer', 'harbor', 'harp', 'hazel', 'heron', 'hill', 'honey', 'hornet', 'husky', 'igloo', 'indigo', 'iris', 'island', 'ivory', 'jacket', 'jade',
  'jelly', 'jewel', 'jigsaw', 'kayak', 'kernel', 'kettle', 'kite', 'koala', 'lagoon', 'larch', 'lark', 'lemon', 'lemur', 'lentil', 'lily', 'linen',
  'llama', 'locket', 'lotus', 'lunar', 'lynx', 'magnet', 'mango', 'maple', 'marble', 'meadow', 'melon', 'mesa', 'meteor', 'mint', 'mitten', 'moose',
  'moss', 'muffin', 'nectar', 'nickel', 'noodle', 'nutmeg', 'oak', 'oasis', 'oat', 'oboe', 'ocean', 'olive', 'onyx', 'opal', 'orange', 'orbit',
  'orchid', 'osprey', 'otter', 'owl', 'oyster', 'paddle', 'panda', 'paper', 'parrot', 'peach', 'pearl', 'pebble', 'pecan', 'pepper', 'piano', 'pickle',
  'pigeon', 'pillow', 'pine', 'planet', 'plum', 'pocket', 'pond', 'poppy', 'puffin', 'quail', 'quartz', 'quilt', 'rabbit', 'radish', 'raven', 'reef',
  'ribbon', 'river', 'robin', 'rocket', 'rose', 'saddle', 'sage', 'salmon', 'scarf', 'shell', 'sierra', 'silver', 'sketch', 'spruce', 'squash', 'stone',
  'summit', 'sunset', 'swan', 'tango', 'tiger', 'timber', 'toast', 'topaz', 'tulip', 'tundra', 'turnip', 'turtle', 'umbra', 'valley', 'velvet', 'violet',
  'wagon', 'walnut', 'walrus', 'whale', 'wheat', 'willow', 'window', 'winter', 'wolf', 'wren', 'yarrow', 'yogurt', 'zebra', 'zenith', 'zephyr', 'zinnia',
]

/** A new suggestion. */
export function suggestPassword(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(4))
  const words = Array.from(bytes, (b) => WORDS[b])
  return `${words.join('-')}-${100 + randomBelow(900)}`
}

/** A random whole number from 0 up to, not including, `n`, with every value as likely. */
function randomBelow(n: number): number {
  // A draw past the last whole multiple of n is drawn again, so no value comes up more often.
  const limit = Math.floor(0x10000 / n) * n
  for (;;) {
    const [draw] = crypto.getRandomValues(new Uint16Array(1))
    if (draw < limit) return draw % n
  }
}
