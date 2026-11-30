/** Joins the class names that are set. */
export const cx = (...names: (string | false | undefined | null)[]) => names.filter(Boolean).join(' ')
