import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import './index.css'
import { App } from './App'
import { NetworkWiringPrototype } from './prototype/network-wiring/NetworkWiringPrototype'

// PROTOTYPE (#140), throwaway: the wiring scheme on mock data, with no appliance behind it.
const prototype = new URLSearchParams(location.search).get('prototype') === 'network-wiring'

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    {prototype ? <NetworkWiringPrototype /> : <App />}
  </StrictMode>,
)
