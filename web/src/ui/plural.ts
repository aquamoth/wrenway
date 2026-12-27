/** A count and its word, the word in the plural unless the count is one: "1 device", "2 devices"; `many` where that is no `s`. */
export const plural = (n: number, word: string, many = `${word}s`) => `${n} ${n === 1 ? word : many}`
