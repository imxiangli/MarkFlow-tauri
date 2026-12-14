import { toast } from '@/store'
import { t } from './i18n'

export function clipboardError(): void {
  toast(t('toast.clipboardError'), 'error')
}

export async function copyText(text: string, success = true): Promise<boolean> {
  try {
    await window.mf.copyText(text)
    if (success) toast(t('toast.copied'), 'success', 1500)
    return true
  } catch {
    clipboardError()
    return false
  }
}
