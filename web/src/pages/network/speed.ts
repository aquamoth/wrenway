// A cable's speed as its badge on the wire says it, short (#140): 100M, 1G, 2.5G.

/** `mbps` Mbit/s, short: `10M`, `100M`, `1G`, `2.5G`, `10G`. */
export function speedText(mbps: number): string {
  return mbps >= 1000 ? `${mbps / 1000}G` : `${mbps}M`
}

/** `mbps` Mbit/s, as said in full: `100 Mbit/s`, `1 Gbit/s`. */
export function speedSaid(mbps: number): string {
  return mbps >= 1000 ? `${mbps / 1000} Gbit/s` : `${mbps} Mbit/s`
}
