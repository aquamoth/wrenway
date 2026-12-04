import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import './index.css'
import { App } from './App'
import { NetworkHubsPrototype } from './prototype/network-hubs/NetworkHubsPrototype'

// PROTOTYPE (#161), throwaway: the network map as a star of hubs, on mock data with no appliance behind it.
const prototype = new URLSearchParams(location.search).get('prototype') === 'network-hubs'

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    {prototype ? <NetworkHubsPrototype /> : <App />}
  </StrictMode>,
)
