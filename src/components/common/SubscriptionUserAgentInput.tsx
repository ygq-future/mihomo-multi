import type React from 'react'
import { SUBSCRIPTION_UA_PRESETS } from '../../constants/profile'
import { Input } from './Input'

export interface SubscriptionUserAgentInputProps {
  id?: string
  label?: string
  header?: React.ReactNode
  value: string
  onChange: (value: string) => void
  onCommit?: (value: string) => void
  placeholder: string
  defaultActionLabel: string
  presets?: readonly string[]
  disabled?: boolean
}

export const SubscriptionUserAgentInput: React.FC<
  SubscriptionUserAgentInputProps
> = ({
  id,
  label,
  header,
  value,
  onChange,
  onCommit,
  placeholder,
  defaultActionLabel,
  presets = SUBSCRIPTION_UA_PRESETS,
  disabled = false,
}) => {
  const trimmed = value.trim()
  const isDefaultActive = trimmed.length === 0

  const handleSelectValue = (next: string) => {
    onChange(next)
    onCommit?.(next)
  }

  const inputElement = (
    <Input
      id={id}
      label={label}
      value={value}
      placeholder={placeholder}
      disabled={disabled}
      clearable={!disabled && Boolean(value)}
      onClear={() => handleSelectValue('')}
      onChange={(e) => onChange(e.target.value)}
      onBlur={() => onCommit?.(value)}
      onKeyDown={(e) => {
        if (e.key === 'Enter' && onCommit) {
          e.preventDefault()
          e.currentTarget.blur()
        }
      }}
      className="font-mono text-xs"
    />
  )

  const presetsElement = (
    <div
      className={`flex flex-wrap items-center gap-1.5 ${
        header ? 'justify-end' : ''
      }`}
    >
      <button
        type="button"
        disabled={disabled}
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => handleSelectValue('')}
        className={`whitespace-nowrap px-2 py-0.5 rounded-md border text-[10px] font-medium transition-colors disabled:opacity-50 disabled:cursor-not-allowed ${
          isDefaultActive
            ? 'bg-primary/10 border-primary/40 text-primary'
            : 'bg-muted/40 border-border text-muted-foreground hover:text-foreground hover:border-foreground/30'
        }`}
      >
        {defaultActionLabel}
      </button>
      {presets.map((preset) => {
        const isActive = trimmed === preset
        return (
          <button
            key={preset}
            type="button"
            disabled={disabled}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => handleSelectValue(preset)}
            className={`whitespace-nowrap px-2 py-0.5 rounded-md border text-[10px] font-mono transition-colors disabled:opacity-50 disabled:cursor-not-allowed ${
              isActive
                ? 'bg-primary/10 border-primary/40 text-primary'
                : 'bg-muted/40 border-border text-muted-foreground hover:text-foreground hover:border-foreground/30'
            }`}
          >
            {preset}
          </button>
        )
      })}
    </div>
  )

  if (header) {
    return (
      <div className="space-y-2 w-full">
        <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-4">
          <div className="space-y-0.5 min-w-0 flex-1">{header}</div>
          <div className="w-full sm:w-60 shrink-0">{inputElement}</div>
        </div>
        {presetsElement}
      </div>
    )
  }

  return (
    <div className="space-y-1.5 w-full">
      {inputElement}
      {presetsElement}
    </div>
  )
}
