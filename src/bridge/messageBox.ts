import { invoke } from '@tauri-apps/api/core'
import type { MessageBoxOptions, Platform } from '@shared/types'

let showing = false

export async function showMessageBox(platform: Platform, options: MessageBoxOptions): Promise<number> {
  const cancel = options.cancelId ?? options.buttons.length - 1
  if (showing || !options.buttons.length) return cancel
  showing = true
  try {
    if (platform === 'darwin') return await invoke<number>('mf_show_message_box', { options })
    return await showDialog(options, cancel)
  } catch (error) {
    console.warn('[message-box]', error)
    return cancel
  } finally {
    showing = false
  }
}

// The Tauri dialog plugin cannot display the fourth action ("Keep for Next Time").
function showDialog(options: MessageBoxOptions, cancel: number): Promise<number> {
  const dialog = document.createElement('dialog')
  dialog.className = 'message-box'
  dialog.setAttribute('role', 'alertdialog')
  dialog.setAttribute('aria-labelledby', 'message-box-title')
  const heading = document.createElement('h2')
  heading.id = 'message-box-title'
  heading.textContent = options.message
  dialog.append(heading)
  if (options.detail) {
    const detail = document.createElement('p')
    detail.id = 'message-box-detail'
    detail.textContent = options.detail
    dialog.setAttribute('aria-describedby', detail.id)
    dialog.append(detail)
  }

  const actions = document.createElement('div')
  options.buttons.forEach((label, i) => {
    const button = document.createElement('button')
    button.textContent = label
    button.autofocus = i === (options.defaultId ?? 0)
    button.className = button.autofocus ? 'btn primary' : 'btn'
    button.onclick = () => dialog.close(String(i))
    actions.append(button)
  })
  dialog.append(actions)
  dialog.onkeydown = (event) => event.stopPropagation()
  document.body.append(dialog)
  return new Promise<number>((resolve) => {
    dialog.onclose = () => resolve(dialog.returnValue === '' ? cancel : Number(dialog.returnValue))
    dialog.showModal()
  }).finally(() => dialog.remove())
}
