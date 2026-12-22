export const PROVIDERS = {
  google: {
    name: 'Google Gemini',
    helpUrl: 'https://aistudio.google.com/app/apikey',
    helpText: 'Google AI Studio',
    label: 'Google API Key',
    sttNote: 'Uses your selected Gemini model for WAV audio transcription.',
    models: [
      { id: 'gemini-2.5-flash', name: 'Gemini 2.5 Flash (Fast)' },
      { id: 'gemini-2.5-pro', name: 'Gemini 2.5 Pro' },
      { id: 'gemini-2.0-flash', name: 'Gemini 2.0 Flash' },
    ],
  },
  openai: {
    name: 'OpenAI',
    helpUrl: 'https://platform.openai.com/api-keys',
    helpText: 'OpenAI Dashboard',
    label: 'OpenAI API Key',
    sttNote: 'Uses OpenAI Whisper (whisper-1) for audio transcription.',
    models: [
      { id: 'gpt-4.1-mini', name: 'GPT-4.1 mini (Fast)' },
      { id: 'gpt-4.1', name: 'GPT-4.1' },
      { id: 'gpt-4o-mini', name: 'GPT-4o mini' },
      { id: 'gpt-4o', name: 'GPT-4o' },
      { id: 'o3-mini', name: 'o3-mini' },
    ],
  },
};

export const MEETING_QUICK_ACTIONS = [
  {
    id: 'reply',
    label: 'Suggest a reply',
    prompt: 'Based on the meeting so far, give me 2 concise, natural ways to respond right now.',
  },
  {
    id: 'ask',
    label: 'What should I ask?',
    prompt: 'Suggest 3 sharp, relevant follow-up questions I could ask right now.',
  },
  {
    id: 'summarize',
    label: 'Summarize so far',
    prompt: 'Give a crisp bullet summary of the key points and decisions discussed so far.',
  },
  {
    id: 'explain',
    label: 'Explain last point',
    prompt: 'Briefly explain the most recent technical term or concept raised in plain English.',
  },
  {
    id: 'actions',
    label: 'Action items',
    prompt: 'List concrete action items, owners (if mentioned), and open questions from this meeting.',
  },
];

export const DEFAULT_SYSTEM_PROMPT_PLACEHOLDER =
  'Default: concise real-time meeting assistant (short bullets, bold key phrases, ready-to-speak replies).';

export function createSession(title = 'New Meeting') {
  return {
    id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
    title,
    createdAt: Date.now(),
    context: '',
    transcript: [],
    messages: [],
  };
}
