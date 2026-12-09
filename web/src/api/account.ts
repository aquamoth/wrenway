// The account this web UI signs in to. The appliance has one so far, the root account, which the
// admin password belongs to (docs/design/first-boot.md); every request about the account, and every
// form a password manager reads its username from (ui/PasswordField.tsx, `AccountName`), names it from
// here, so a second account later is a change in one place.
import { api } from './client'

/** The account's id, as the appliance names it, and as password managers save it. */
export const ACCOUNT = 'root'

/** Signs this browser in to the account with `password`; the appliance sets the session's cookie. */
export const signIn = (password: string) => api.POST('/api/v1/accounts/{id}/sessions', { params: { path: { id: ACCOUNT } }, body: { password } })

/** Changes the account's password. */
export const changePassword = (password: string) => api.PATCH('/api/v1/accounts/{id}', { params: { path: { id: ACCOUNT } }, body: { spec: { password } } })
