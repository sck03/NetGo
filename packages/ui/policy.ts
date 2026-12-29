import type { AdminSummary } from './models.generated.ts'

export function policyApplied(state: Partial<AdminSummary>, minimum = 0): boolean {
  return state.revision !== undefined && state.revision >= minimum &&
    state.observed_revision === state.revision && state.gateway_recovering === false &&
    state.last_error === '' && state.runtime?.checks.some(check => check.name === 'gateway' && check.status === 'ok') === true
}
