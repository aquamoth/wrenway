# The website

`website/` is the product's website: Astro, TypeScript and Tailwind, built into static files. It shares nothing with `web/`, the router's own page.

- **Run it**: `pnpm install`, then `pnpm dev`, in `website/`. `pnpm build` checks the types and writes `dist/`; `pnpm preview` serves that.
- **Where it is served**: `SITE_URL` (the full address, for links that others share) and `BASE_PATH` (when it isn't at the root) are read from the environment when it is built. No address of ours is in the repo.
- **Its words**: the front page's sections are in `src/components/`, the night's scenes in `src/data/night.ts`, the lessons in `src/data/lessons.ts`, the film's words and chapters in `src/data/film.ts`, the questions in `src/pages/questions.astro`. Say only what a merged build does; what is missing is listed in `src/components/NotYet.astro`, so a feature that arrives leaves that list in the same pull request.
- **Its films and moving pictures** go in `public/media/`, which git ignores: they are large and still changing. Without them the pages build, but the film's place is empty and the night is black, so a build without them isn't one to publish. The still pictures are in `src/assets/`.
  - `film/`: `wrenway.mp4`, `poster.jpg`, `captions.vtt`. Its length and chapters are in `src/data/film.ts`.
  - `lessons/<id>/`: `film.mp4`, `poster.webp`, `captions.vtt`, `chapters.json`. A lesson without them shows `src/assets/lesson-<id>.jpg` and its steps.
  - `night/wide/` and `night/tall/`: the scrolled night, one picture per frame. `hero/`, `clips/` and `audio/`: loops, the product's screens and the wren's song.
- **The mark** is `src/components/Mark.astro`, with the files to download in `public/brand/`.
