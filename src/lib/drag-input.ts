export const dragActivationDistance = 6;

export function hasDragDistance(deltaX: number, deltaY: number): boolean {
  return Math.hypot(deltaX, deltaY) > dragActivationDistance;
}
