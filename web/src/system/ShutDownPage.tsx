// The page after a factory reset the appliance accepted: a full page of its own, in place of the
// daily view. The box erases everything and powers off, so the page follows nothing live and has no
// banner: losing the router is what it expects. It says what happens, once, and nothing on it moves:
// the page can't tell when the box is off, only that it is going.
export function ShutDownPage() {
  return (
    <div className="pt-safe">
      <main className="mx-auto flex min-h-dvh w-full max-w-md flex-col px-5 pt-6">
        {/* As far down as the sign-in page's title. */}
        <h1 className="mt-17 text-center text-3xl font-bold">Factory reset</h1>
        <p className="mt-8 text-slate-600">The router is erasing everything, and then it shuts down. Once it is off, it can be unplugged and handed on.</p>
        <p className="mt-4 text-slate-600">When it is turned on again, it starts at first boot, as it did when it was new.</p>
      </main>
    </div>
  )
}
