# The website

`website/` is the product's website: Astro, TypeScript and Tailwind, built into static files. It shares nothing with `web/`, the router's own page.

- **Run it**: `pnpm install`, then `pnpm dev`, in `website/`. `pnpm build` checks the types and writes `dist/`; `pnpm preview` serves that.
- **Where it is served**: `SITE_URL` (the full address, for links that others share) and `BASE_PATH` (when it isn't at the root) are read from the environment when it is built. No address of ours is in the repo.
- **Where a security problem is reported**: `security@` the host in `SITE_URL`, on the Questions page and in `/.well-known/security.txt`, beside GitHub’s own private form. That mailbox has to exist before the site is published, and the file is valid for eleven months from the build, so publish again before then.
- **Its words**: the front page's sections are in `src/components/`, what it does in `src/components/Does.astro` (three tasks, with pictures) and `src/data/does.ts` (the rest), the evening's hours in `src/data/evening.ts`, the lessons in `src/data/lessons.ts`, the film's words in `src/data/film.ts`, the questions in `src/pages/questions.astro`. Say only what a merged build does; what is missing is an answer in `questions.astro` and not on the front page, so a feature that arrives leaves that answer in the same pull request.
- **Its films and moving pictures** go in `public/media/`, which git ignores: they are large and still changing. Without them the pages build, but the film's place and the evening's house are empty, so a build without them isn't one to publish. The still pictures are in `src/assets/`, the product's own screens in `src/assets/screens/`: real ones, of the simulator with a made-up family, so take them again when those pages change.
  - `film/`: `wrenway.mp4`, `poster.jpg`, `captions.vtt`. Its length is in `src/data/film.ts`.
  - `lessons/<id>/`: `film.mp4`, `poster.webp`, `captions.vtt`, `chapters.json`. A lesson without them shows `src/assets/lesson-<id>.jpg` and its steps.
  - `house/evening.mp4`: the house from dusk to night, and then the same way back, so that it can play in both directions. `hero/`: the wren's flight, and the loop that begins on its last picture, each also cut for a phone (`-small`). `clips/`: the network map being arranged.
- **The mark** is `src/components/Mark.astro`, with the files to download in `public/brand/`.
