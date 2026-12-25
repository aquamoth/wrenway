// The picture of each lesson that has no film yet: `src/assets/lesson-<id>.jpg`.
import type { ImageMetadata } from 'astro'

const all = import.meta.glob<{ default: ImageMetadata }>('../assets/lesson-*.jpg', { eager: true })

export const lessonPicture = (id: string): ImageMetadata | undefined => all[`../assets/lesson-${id}.jpg`]?.default
