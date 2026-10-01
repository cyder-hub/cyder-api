import { computed, ref, shallowRef, watch, type ComputedRef } from "vue";
import { pruneBatchSelection, selectBatchPage, toggleBatchSelection } from "./modelBatchState.ts";

export function useModelBatchSelection<T extends {id:number}>(visible: ComputedRef<T[]>, context: ComputedRef<string>) {
  const selected = ref(new Set<number>());
  const limit = ref(false);
  const open = ref(false);
  const openedModels = shallowRef<T[]>([]);
  const selectedModels = computed(() => open.value ? openedModels.value.map(model => visible.value.find(current => current.id === model.id) ?? model) : visible.value.filter(model => selected.value.has(model.id)));
  const all = computed(() => visible.value.length > 0 && visible.value.every(model => selected.value.has(model.id)));
  function toggle(id:number,checked:boolean) { if (!visible.value.some(model => model.id === id)) return; const next=toggleBatchSelection(selected.value,id,checked);selected.value=next.selected;limit.value=next.limit; }
  function selectPage(checked:boolean) { const next=selectBatchPage(selected.value,visible.value,checked);selected.value=next.selected;limit.value=next.limit; }
  watch(open, value => {
    if (value) openedModels.value = visible.value.filter(model => selected.value.has(model.id));
    else { openedModels.value = []; selected.value = pruneBatchSelection(selected.value, visible.value); }
  }, { flush: "sync" });
  watch(context,()=>{selected.value=new Set();limit.value=false;open.value=false;},{flush:"sync"});
  watch(()=>visible.value.map(model=>model.id).join(","),()=>{if (!open.value) selected.value=pruneBatchSelection(selected.value,visible.value);},{flush:"sync"});
  return { selected,selectedModels,all,limit,open,toggle,selectPage };
}
