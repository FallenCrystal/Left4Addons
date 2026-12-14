import { cleanup, createEvent, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { Select } from './Select';

describe('Select primitive hardening regressions', () => {
  afterEach(() => {
    cleanup();
  });

  it('does not spontaneously reopen when disabled transitions false -> true -> false', () => {
    const onChange = vi.fn();
    const options = [
      { value: 'a', label: 'Option A' },
      { value: 'b', label: 'Option B' },
    ];

    const { rerender } = render(
      <Select value="a" options={options} onChange={onChange} ariaLabel="Fruit" />,
    );

    // Open menu
    fireEvent.click(screen.getByRole('combobox', { name: 'Fruit' }));
    expect(screen.getByRole('listbox', { name: 'Fruit' })).toBeTruthy();

    // Disable while open -> closes menu
    rerender(
      <Select value="a" options={options} onChange={onChange} ariaLabel="Fruit" disabled />,
    );
    expect(screen.queryByRole('listbox', { name: 'Fruit' })).toBeNull();

    // Re-enable -> must remain closed instead of popping back open
    rerender(
      <Select value="a" options={options} onChange={onChange} ariaLabel="Fruit" disabled={false} />,
    );
    expect(screen.queryByRole('listbox', { name: 'Fruit' })).toBeNull();
  });

  it('allows native scrollbar mousedown on the scroll container while preventing blur on options', () => {
    const onChange = vi.fn();
    const options = [
      { value: 'a', label: 'Option A' },
      { value: 'b', label: 'Option B' },
    ];

    render(<Select value="a" options={options} onChange={onChange} ariaLabel="Tags" />);
    fireEvent.click(screen.getByRole('combobox', { name: 'Tags' }));

    const listbox = screen.getByRole('listbox', { name: 'Tags' });
    const containerMouseDown = createEvent.mouseDown(listbox);
    fireEvent(listbox, containerMouseDown);
    expect(containerMouseDown.defaultPrevented).toBe(false);

    const optionBtn = screen.getByRole('option', { name: 'Option B' });
    const optionMouseDown = createEvent.mouseDown(optionBtn);
    fireEvent(optionBtn, optionMouseDown);
    expect(optionMouseDown.defaultPrevented).toBe(true);
  });
});
