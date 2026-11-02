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
        engine_outdated: 'The running Hostify engine does not support this AI feature. Closing the window or tray app does not stop the engine. Install the current Hostify build during a maintenance window; replacing the engine interrupts hosting. If the problem remains, check whether an older engine is running from another installation or build folder.',
        unsupported_format: 'This file type is not supported. Use a .txt, .md or text-based .pdf file.',
        file_too_large: 'This file is larger than the 25 MB limit.',
        too_many_pages: 'This PDF has more than the 2,000 page limit.',
        content_too_large: 'This document has more text than the limit allows. Split it into smaller files.',
        extraction_failed: 'The text could not be read from this file. Check that it is valid, then try again.',
        extraction_timeout: 'Reading this file took too long and was stopped. Try a smaller file.',
        no_text: 'No usable text was found. Scanned PDFs need OCR, which is not supported.',
        encrypted_pdf: 'This PDF is encrypted. Save a copy without a password, then import that.',
        duplicate: 'This document is already in your knowledge sources.',
        unsafe_path: 'This file cannot be imported from its location. Copy it to a regular folder and try again.',
        source_unavailable: 'A selected source is unavailable. Remove it from the assistant or finish importing it.',
        port_in_use: 'Another program is using this port. Choose a different port and try again.',
        invalid_model_name: 'This is not a model name Hostify accepts. Use a name like llama3.2:1b or hf.co/owner/repo:Q4_K_M. Links and other registries are not accepted.',
        model_not_found: 'The source has no model with this name. It may be private or gated.',
        source_unavailable_network: 'The model source could not be reached. Check your connection and try again.',
        source_invalid_response: 'The model source sent a response Hostify could not read.',
        insufficient_disk: 'There is not enough free disk space for this download. Free some space and try again.',
        model_incompatible: 'This model cannot chat, so it cannot be used by an assistant.',
        model_load_failed: 'Ollama could not load this model. It was not replaced with another model.',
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
/** The code of a structured engine error, if the value has one. */
export function errorCode(error: unknown): string | undefined {
    if (error && typeof error === 'object' && 'code' in error)
        return String(error.code);
    return undefined;
}
/** Text for a failed AI request: known codes get next steps, anything else keeps its own message. */
export function requestErrorText(error: unknown): string {
    const code = errorCode(error);
    if (code && code !== 'internal' && KNOWN_CODES.has(code))
        return chatError(code);
    return errorText(error);
}
const KNOWN_CODES = new Set([
    'runtime_offline', 'model_missing', 'insufficient_memory', 'queue_full', 'context_overflow', 'input_too_large',
    'timeout', 'interrupted', 'cancelled', 'disabled', 'engine_outdated', 'port_in_use', 'invalid_model_name',
    'model_not_found', 'source_invalid_response', 'insufficient_disk', 'model_incompatible', 'model_load_failed',
]);
const OUTDATED_TEXT = chatError('engine_outdated');
/** Recovery text for the settings notice. Generic retry advice would mislead when the engine is too old. */
export function engineNotice(error: string | undefined): { title: string; body: string } {
    if (error === OUTDATED_TEXT || error?.startsWith('The running Hostify engine does not support'))
        return { title: 'This engine needs an update', body: OUTDATED_TEXT };
    return { title: 'AI Studio settings unavailable', body: 'Check the engine connection and try again.' };
}
