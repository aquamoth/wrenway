// The suggested admin password: four short words and a number, easy to read aloud and to type
// once, such as `otter-maple-canyon-ember-4172`. It is 32 characters at most, which fit the field
// on a narrow phone.
//
// Each word is one of 512 and the number one of 9000, all picked by the browser's own
// cryptographic random generator (`crypto.getRandomValues`), never `Math.random`. That is
// 4 × 9 + log2(9000) ≈ 49 bits: about 6 × 10^14 passwords. Each guess costs an Argon2 hash (see
// the core's `credentials.rs`): on the appliance, two at a time; and from a copy of the store,
// 19 MiB of memory a guess on any hardware. At a generous ten thousand guesses a second, trying
// half of them takes about a thousand years.

/** 512 common, plain English words of 3 to 6 letters, so a suggestion fits a phone's field. */
const WORDS = [
  'acorn', 'acre', 'adobe', 'agate', 'alder', 'almond', 'amber', 'anchor', 'anvil', 'apple', 'apron', 'aqua', 'arbor', 'arch', 'arrow', 'aspen',
  'atlas', 'attic', 'autumn', 'bacon', 'badge', 'badger', 'bagel', 'ball', 'banana', 'banjo', 'banner', 'bark', 'barley', 'barrel', 'basil', 'basket',
  'baton', 'bay', 'beach', 'beacon', 'bean', 'bear', 'beaver', 'bee', 'beetle', 'bell', 'bench', 'berry', 'birch', 'bison', 'blimp', 'bloom',
  'blue', 'bluff', 'boat', 'bobcat', 'bonnet', 'book', 'boot', 'bottle', 'bowl', 'branch', 'brass', 'bread', 'breeze', 'brick', 'bridge', 'bronze',
  'brook', 'brush', 'bucket', 'buckle', 'bugle', 'butter', 'button', 'cabin', 'cable', 'cactus', 'cake', 'calf', 'camel', 'camera', 'candle', 'candy',
  'canoe', 'canvas', 'canyon', 'card', 'carrot', 'cat', 'cave', 'cedar', 'cello', 'chain', 'chair', 'chalk', 'cheese', 'cherry', 'chess', 'cider',
  'clay', 'cliff', 'cloak', 'clock', 'cloud', 'clover', 'coast', 'cobalt', 'cocoa', 'coin', 'comb', 'comet', 'cookie', 'coral', 'corn', 'cotton',
  'cougar', 'cove', 'crab', 'cradle', 'crane', 'crayon', 'cream', 'creek', 'crepe', 'crow', 'crown', 'cumin', 'cymbal', 'daisy', 'dawn', 'deer',
  'delta', 'denim', 'desert', 'desk', 'dew', 'dingo', 'domino', 'donkey', 'door', 'dove', 'dragon', 'drawer', 'drum', 'duck', 'dune', 'dusk',
  'eagle', 'easel', 'echo', 'elbow', 'elk', 'elm', 'ember', 'fable', 'falcon', 'fawn', 'fence', 'fern', 'ferret', 'ferry', 'fiddle', 'field',
  'fig', 'finch', 'fjord', 'flag', 'flame', 'flask', 'flint', 'flour', 'flute', 'fog', 'forest', 'fork', 'fossil', 'fox', 'frame', 'frog',
  'frost', 'fudge', 'funnel', 'galaxy', 'garden', 'garnet', 'gate', 'gecko', 'gerbil', 'geyser', 'ginger', 'glade', 'glass', 'glen', 'globe', 'glove',
  'goat', 'gold', 'gong', 'goose', 'gorge', 'grape', 'grass', 'gravel', 'green', 'grove', 'guitar', 'gull', 'hammer', 'harbor', 'hare', 'harp',
  'hat', 'hawk', 'hazel', 'hedge', 'helmet', 'heron', 'hill', 'hippo', 'honey', 'horn', 'hornet', 'horse', 'hound', 'husky', 'igloo', 'iguana',
  'indigo', 'iris', 'iron', 'island', 'isle', 'ivory', 'jacket', 'jade', 'jaguar', 'jam', 'jay', 'jelly', 'jewel', 'jigsaw', 'jungle', 'kayak',
  'kazoo', 'kernel', 'kettle', 'key', 'kite', 'kitten', 'kiwi', 'koala', 'ladder', 'lagoon', 'lake', 'lamb', 'lamp', 'larch', 'lark', 'lava',
  'leaf', 'lemon', 'lemur', 'lentil', 'lilac', 'lily', 'lime', 'linen', 'lion', 'lizard', 'llama', 'locket', 'lotus', 'lunar', 'lute', 'lynx',
  'magnet', 'magpie', 'mango', 'maple', 'marble', 'maroon', 'marsh', 'mask', 'mauve', 'meadow', 'medal', 'melon', 'mesa', 'meteor', 'mink', 'mint',
  'mirror', 'mist', 'mitten', 'mocha', 'monkey', 'moon', 'moose', 'moss', 'moth', 'mouse', 'muffin', 'napkin', 'navy', 'nectar', 'nickel', 'noodle',
  'nutmeg', 'oak', 'oar', 'oasis', 'oat', 'oboe', 'ocean', 'olive', 'onion', 'onyx', 'opal', 'orange', 'orbit', 'orca', 'orchid', 'organ',
  'oriole', 'osprey', 'otter', 'oven', 'owl', 'oyster', 'paddle', 'panda', 'papaya', 'paper', 'parrot', 'pasta', 'pastry', 'peach', 'peak', 'pear',
  'pearl', 'pebble', 'pecan', 'pencil', 'pepper', 'petal', 'piano', 'pickle', 'pigeon', 'pillow', 'pine', 'pink', 'pizza', 'planet', 'plate', 'plow',
  'plum', 'pocket', 'pollen', 'pond', 'pony', 'poodle', 'pool', 'poppy', 'puffin', 'pulley', 'puma', 'puzzle', 'quail', 'quartz', 'quill', 'quilt',
  'rabbit', 'radio', 'radish', 'rain', 'rake', 'raven', 'reef', 'rhino', 'ribbon', 'rice', 'ridge', 'ring', 'river', 'robin', 'rock', 'rocket',
  'root', 'rope', 'rose', 'ruler', 'rust', 'saddle', 'sage', 'sail', 'salad', 'salmon', 'sand', 'satin', 'scale', 'scarf', 'scroll', 'sea',
  'seal', 'seed', 'shark', 'sheep', 'shelf', 'shell', 'shore', 'shovel', 'shrimp', 'sierra', 'silk', 'silver', 'sketch', 'sky', 'slate', 'sled',
  'slope', 'sloth', 'snail', 'snake', 'snow', 'sock', 'sofa', 'soil', 'soup', 'spice', 'spool', 'spoon', 'spring', 'spruce', 'squash', 'squid',
  'stamp', 'star', 'steel', 'stone', 'stool', 'stork', 'storm', 'straw', 'stream', 'string', 'sugar', 'summit', 'sun', 'sunset', 'surf', 'swan',
  'table', 'taco', 'tango', 'tapir', 'tea', 'teal', 'tent', 'thorn', 'tide', 'tiger', 'tile', 'timber', 'toad', 'toast', 'toffee', 'topaz',
  'torch', 'towel', 'trail', 'tree', 'trout', 'trunk', 'tuba', 'tulip', 'tuna', 'tundra', 'turnip', 'turtle', 'umbra', 'valley', 'vase', 'velvet',
  'vine', 'viola', 'violet', 'violin', 'waffle', 'wagon', 'walnut', 'walrus', 'wand', 'watch', 'wave', 'whale', 'wheat', 'wheel', 'willow', 'wind',
  'window', 'winter', 'wolf', 'wombat', 'wood', 'wool', 'wren', 'yak', 'yarrow', 'yogurt', 'zebra', 'zenith', 'zephyr', 'zinc', 'zinnia', 'zipper',
]

/** A new suggestion. */
export function suggestPassword(): string {
  const words = Array.from({ length: 4 }, () => WORDS[randomBelow(WORDS.length)])
  return `${words.join('-')}-${1000 + randomBelow(9000)}`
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
