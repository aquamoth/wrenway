// What each lesson's film really is, read from the files beside it when the site is built: its
// length, and where each step begins.
import { existsSync, readFileSync } from 'node:fs'
import { join } from 'node:path'

export interface FilmFacts {
  length: number
  steps: { at: number; title: string }[]
}

export function filmFacts(id: string): FilmFacts | undefined {
  const file = join(process.cwd(), 'public', 'media', 'lessons', id, 'chapters.json')
  if (!existsSync(file)) return undefined
  return JSON.parse(readFileSync(file, 'utf8')) as FilmFacts
}
