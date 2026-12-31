// The hardware simulator's command line against the real core, without the web UI.
import { dhcpArea, expect, networksArea, radiusArea, test } from './testbed'

test('a device reported from the command line is in Home before Activate, and the simulator shows it in the captive setup group', async ({ testbed }) => {
  await testbed.start()

  const lease = JSON.parse(await testbed.sim('lease', '02:00:00:00:00:0A', '--hostname', 'tv'))
  expect(lease).toEqual({ hardware_address: '02:00:00:00:00:0a', ip_address: expect.any(String), hostname: 'tv' })

  await expect.poll(async () => ((await testbed.get('/api/v1/devices')).body as { items: unknown[] }).items).toEqual([
    expect.objectContaining({ spec: { name: 'tv', group: 'home', paused: false } }),
  ])
  // Before Activate the access groups are there with their rules, but nobody is routed: every device is in the
  // setup group, which is captive, reaches the management and nothing else, and is the default group.
  await expect.poll(async () => JSON.parse(await testbed.sim('show'))).toEqual({
    networks: networksArea(null),
    reachability: {
      groups: [
        { id: 'home', devices: [], reaches: ['home', 'untrusted', 'visitors', 'infrastructure'], internet: true, management: true, captive: false, sites: false },
        { id: 'visitors', devices: [], reaches: [], internet: true, management: false, captive: false, sites: false },
        { id: 'untrusted', devices: [], reaches: [], internet: true, management: false, captive: false, sites: false },
        { id: 'infrastructure', devices: [], reaches: [], internet: true, management: false, captive: false, sites: false },
        { id: 'setup', devices: ['02:00:00:00:00:0a'], reaches: [], internet: false, management: true, captive: true, sites: false },
      ],
      default_group: 'setup',
      black_hole: [],
      black_hole_ports: [],
      paused: [],
    },
    rate_limits: { groups: [{ id: 'untrusted', devices: [], download_kbps: 1000, upload_kbps: 1000 }] },
    dhcp: dhcpArea([1, 2, 3, 4]),
    internet_off: { groups: [] },
    name_filters: { filters: [] },
    radius: radiusArea(),
    wifi: null,
    plugins: null,
    alarm: { wake_at: null },
    // Nothing answers SNMP until `wrenway-sim snmp` says so, the box hasn't restarted, no port was
    // bounced, no RADIUS Disconnect sent and nobody taken off the box's own Wi-Fi. It isn't live, so
    // its HAL lists no disk, and it was never installed.
    snmp: [],
    reboots: 0,
    bounced: [],
    disconnected: [],
    dropped_from_wifi: [],
    live: false,
    disks: [],
    installed_on: null,
    plugin_states: { plugins: [], free_bytes: 2 ** 30, memory_mib: 4096, hardware: [] },
  })
})

test('the core hands the simulator a networks state that names the WAN port', async ({ testbed }) => {
  await testbed.start()
  const networks = async () => JSON.parse(await testbed.sim('show')).networks
  await expect.poll(networks).toEqual(networksArea(null))

  const reported = JSON.parse(await testbed.sim('upstream', '2'))
  expect(reported).toEqual({
    port: 2,
    lease: { address: '198.51.100.102', gateway: '198.51.100.1', obtained: expect.any(String), internet: false },
    listened: true,
  })
  await expect.poll(networks).toEqual(networksArea(2))

  expect(JSON.parse(await testbed.sim('unplug', '2'))).toEqual({ port: 2, listened: true })
  await expect.poll(networks).toEqual(networksArea(null))
})

test('before Activate an upstream lease in the LAN subnet makes the core pick another, which the simulator is handed', async ({ testbed }) => {
  await testbed.start()
  const networks = async () => JSON.parse(await testbed.sim('show')).networks
  await expect.poll(networks).toEqual(networksArea(null))
  const appliance: string = (await networks()).lan_address
  const inTheLan = appliance.replace(/\.1$/, '.20')

  const reported = JSON.parse(await testbed.sim('upstream', '2', '--address', inTheLan))

  expect(reported.lease).toMatchObject({ address: inTheLan, gateway: appliance })
  await expect.poll(async () => (await networks()).lan_address).not.toEqual(appliance)
  expect(await networks()).toEqual(networksArea(2))
})

test('the simulator refuses an upstream address that is not an IPv4 address', async ({ testbed }) => {
  await testbed.start()

  await expect(testbed.sim('upstream', '2', '--address', 'example.com')).rejects.toThrow(/InvalidAddress/)
})

test('the simulator refuses a cable in a port its box does not have', async ({ testbed }) => {
  await testbed.start()

  await expect(testbed.sim('upstream', '5')).rejects.toThrow(/InvalidPort/)
})

test('a box started with one port and a radio of its own: the modem in its port is the WAN, nothing is served by cable, and its radio is handed the Wi-Fi', async ({ testbed }) => {
  // A bare board (#271): one port, and a radio that serves one network at a time.
  await testbed.startSimulator(['--ports', '1', '--radio', 'one-network'])
  await testbed.startCore()
  const shown = async () => JSON.parse(await testbed.sim('show'))
  const wan = async () => ((await testbed.get('/api/v1/wans/1')).body as { spec: { port: number | null }; status: { ports: number[] } })

  // Its handshake names its one port, and no cable goes into another.
  expect((await wan()).status.ports).toEqual([1])
  await expect(testbed.sim('upstream', '2')).rejects.toThrow(/InvalidPort/)
  await expect(testbed.sim('lease', '02:00:00:00:00:0A', '--port', '2')).rejects.toThrow(/InvalidPort/)
  // Before Activate its radio is handed the setup Wi-Fi: no name yet.
  await expect.poll(async () => (await shown()).wifi).toEqual({ name: null, country: null, on_screen: true, on_router: true })

  await testbed.sim('upstream', '1', '--internet')
  await expect.poll(async () => (await wan()).spec.port).toBe(1)
  await expect.poll(async () => (await shown()).networks.wan).toBe(1)
  expect((await shown()).dhcp.ports).toEqual([])

  // From Activate on, the household's.
  const { name } = ((await testbed.get('/api/v1/wifi')).body as { spec: { name: string } }).spec
  await testbed.activate()
  await expect.poll(async () => (await shown()).wifi).toEqual({ name, country: null, on_screen: true, on_router: true })
})

test('the simulator refuses the internet on a port with nothing upstream', async ({ testbed }) => {
  await testbed.start()

  await expect(testbed.sim('internet', '3', 'up')).rejects.toThrow(/NoUpstream/)
})

test('the simulator refuses a hardware address that is not one', async ({ testbed }) => {
  await testbed.start()

  await expect(testbed.sim('lease', 'not-an-address')).rejects.toThrow(/InvalidHardwareAddress/)
})

test('the simulator refuses to take a device off the network that never asked for an address or answers SNMP', async ({ testbed }) => {
  await testbed.start()

  await expect(testbed.sim('leave', '02:00:00:00:00:09')).rejects.toThrow(/NoSuchDevice/)
  await expect(testbed.sim('leave', 'not-an-address')).rejects.toThrow(/InvalidHardwareAddress/)
})

test('a switch that answers SNMP is on the network until it leaves, and answers again once told to', async ({ testbed }) => {
  await testbed.start()
  const answering = async () => JSON.parse(await testbed.sim('show')).snmp

  await testbed.answering('switch', '127.0.3.10', '02:00:00:00:00:21', 'hall-switch', 'Example GS-8')
  expect(await answering()).toEqual([expect.objectContaining({ hardware_address: '02:00:00:00:00:21', name: 'hall-switch' })])

  expect(JSON.parse(await testbed.sim('leave', '02:00:00:00:00:21'))).toEqual({ hardware_address: '02:00:00:00:00:21', online: false })
  expect(await answering()).toEqual([])

  // Its address is free again, so it can answer there again.
  await testbed.answering('switch', '127.0.3.10', '02:00:00:00:00:21', 'hall-switch', 'Example GS-8')
  expect(await answering()).toHaveLength(1)
})

test('drift sent from the command line is logged by the core, a warning when repaired and an error when not', async ({ testbed }) => {
  await testbed.start()

  const repaired = JSON.parse(await testbed.sim('drift', 'reachability', 'a rule was added to the inet table by nft (pid 4242)'))
  expect(repaired).toEqual({
    area: 'reachability',
    detail: 'a rule was added to the inet table by nft (pid 4242)',
    seen: expect.any(String),
    repaired: true,
  })
  await expect.poll(() => testbed.coreLog()).toMatch(/WARN .*drift in reachability .*repaired it: a rule was added to the inet table by nft \(pid 4242\)/)

  expect(JSON.parse(await testbed.sim('drift', 'standing', 'the resolver stopped', '--unrepaired'))).toMatchObject({ repaired: false })
  await expect.poll(() => testbed.coreLog()).toMatch(/ERROR .*drift in standing .*couldn't repair it: the resolver stopped/)
})

test('the simulator refuses drift in an area the contract does not have', async ({ testbed }) => {
  await testbed.start()

  await expect(testbed.sim('drift', 'firewall', 'something changed')).rejects.toThrow(/InvalidArea/)
})

test('the core refuses a HAL of another contract version, and stops with exit code 3', async ({ testbed }) => {
  await testbed.startSimulator(['--contract-version', '999'])

  expect(await testbed.coreExitCode()).toBe(3)
})
