/**
 * The operation id of an import attempt.
 *
 * A retry of the same import sends the id of the attempt: the backend may have completed it already, and answers with that result instead of importing everything twice. An import that changed (another file, name, place...) is another attempt, and gets another id: the backend refuses an id that comes back with another import.
 */
export default class ImportAttempt {
	private key = "";
	private id = "";

	/** The operation id for the import described by `payload`. */
	public for(payload: unknown): string {
		const key = JSON.stringify(payload);
		if (key !== this.key) {
			this.key = key;
			this.id = crypto.randomUUID();
		}
		return this.id;
	}
}
