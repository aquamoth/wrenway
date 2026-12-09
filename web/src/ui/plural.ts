/** A count and its word, the word in the plural unless the count is one: "1 device", "2 devices". */
export const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`
