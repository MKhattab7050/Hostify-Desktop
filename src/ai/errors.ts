/** Describe an error and, where possible, the user's next step. */
export function chatError(code: string): string {
    const messages: Record<string, string> = {
        runtime_offline: 'Ollama is offline. Start Ollama and check again.',
        model_missing: 'The model is missing. Download it in Models.',
        insufficient_memory: 'There is not enough available memory. Close other apps or choose a smaller model.',
        queue_full: 'The queue is full. Wait for another request to finish.',
        context_overflow: 'The conversation is too long. Start a new conversation or reduce its context.',
        input_too_large: 'The message is too long. Shorten it and try again.',
        timeout: 'The request timed out. Check Ollama and try again.',
        interrupted: 'The response was interrupted. Regenerate it to continue.',
        cancelled: 'The response was stopped.',
        invalid_input: 'The input is invalid. Check it and try again.',
        not_found: 'The requested item was not found. Refresh and try again.',
        disabled: 'AI Studio is disabled. Enable it in settings.',
        internal: 'The request failed. Check Ollama and try again.',
    };
    return messages[code] ?? 'The request failed. Check Ollama and try again.';
}
export function errorText(error: unknown): string {
    if (typeof error === 'string')
        return error;
    if (error && typeof error === 'object' && 'message' in error)
        return String(error.message);
    return 'Something went wrong.';
}
