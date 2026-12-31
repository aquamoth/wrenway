// What is wrong with the internet, or a phone it can go over, in its sheet: a card outlined orange, as
// an anomaly's is, with what to do about it.
export function Warning({ title, children }: { title?: string; children?: string }) {
  return (
    <div role="alert" className="mt-4 rounded-2xl border border-orange-300 bg-orange-50 p-4 text-orange-950">
      {title && <p className="font-medium">{title}</p>}
      {children && <p className={title ? 'mt-1 text-sm text-orange-900' : 'font-medium'}>{children}</p>}
    </div>
  )
}
