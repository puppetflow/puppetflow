import { useMemo } from 'react';
import NodeConfigModal from '../NodeConfigModal/NodeConfigModal';
import {
    canDeactivateNode,
    EMPTY_OUTPUT_PORT_SET,
    getConnectedOutputPortsByNode,
    shouldDeactivateNodes,
} from '../utils/node';
import { canArrangeSelection } from '../utils/layout';
import CanvasCodePreview from './Canvas/CanvasCodePreview';
import CanvasControls from './Canvas/CanvasControls';
import CanvasMiniMap from './Canvas/CanvasMiniMap';
import ContextMenu from './ContextMenu/ContextMenu';
import NodePicker from './NodePicker/NodePicker';
import type { NodalEditorPaneController } from '../hooks/useNodalEditorPaneController';
import { analyzeStructuredGraph } from '../utils/edges';

interface NodalEditorOverlaysProps {
    controller: NodalEditorPaneController;
}

export default function NodalEditorOverlays({ controller }: NodalEditorOverlaysProps) {
    const {
        activeCategoryKey,
        addNode,
        addStickyNote,
        callEntries,
        canvasMode,
        canvasRef,
        canvasViewActions,
        canCopySelection,
        canPasteNodes,
        canSwapSelection,
        contextMenu,
        contextNode,
        copySelectedNodes,
        duplicateNode,
        duplicateSelectedNodes,
        editingAutocompleteContext,
        editingConnectedNodes,
        editingCurrentSiteUrl,
        editingNodeCurrent,
        editingNodeIsFinally,
        edges,
        flow,
        generatedCode,
        holdMiniMap,
        latestRun,
        miniMapFading,
        nodes,
        pasteNodesFromClipboard,
        pendingConnectionTarget,
        pendingEdgeInsertion,
        pickerOpen,
        readOnly,
        refreshSnippets,
        releaseMiniMap,
        renameNode,
        replaceNodeCall,
        resolvedTheme,
        runProgress,
        search,
        selectedEditableNodes,
        selectedNodeIds,
        setEditingNode,
        setSearch,
        setViewport,
        showMiniMap,
        snippetsRefreshing,
        swapSelectedNodes,
        toggleNodeDeactivation,
        toggleNodeOrSelectionDeactivation,
        updateNodeValue,
        viewport,
        visibleEntries,
    } = controller;

    const reorderTargetsSelection = useMemo(
        () => canArrangeSelection(nodes, selectedNodeIds),
        [nodes, selectedNodeIds],
    );

    const editingConnectedOutputPorts = useMemo(() => (
        editingNodeCurrent
            ? getConnectedOutputPortsByNode(edges).get(editingNodeCurrent.id) ?? EMPTY_OUTPUT_PORT_SET
            : EMPTY_OUTPUT_PORT_SET
    ), [edges, editingNodeCurrent]);
    const editingPreviewNodes = useMemo(() => {
        if (!editingNodeCurrent) return [];

        const nodeById = new Map(nodes.map(node => [node.id, node]));
        const incomingByNodeId = new Map<string, string[]>();
        edges.forEach(edge => {
            incomingByNodeId.set(edge.targetNodeId, [
                ...(incomingByNodeId.get(edge.targetNodeId) ?? []),
                edge.sourceNodeId,
            ]);
        });
        const distances = new Map<string, number>();
        const queue = [{ nodeId: editingNodeCurrent.id, distance: 0 }];

        while (queue.length > 0) {
            const current = queue.shift();
            if (!current) continue;
            for (const sourceNodeId of incomingByNodeId.get(current.nodeId) ?? []) {
                const distance = current.distance + 1;
                const previousDistance = distances.get(sourceNodeId);
                if (previousDistance !== undefined && previousDistance <= distance) continue;
                distances.set(sourceNodeId, distance);
                queue.push({ nodeId: sourceNodeId, distance });
            }
        }

        return [...distances.entries()]
            .map(([nodeId, distance]) => ({ node: nodeById.get(nodeId), distance }))
            .filter((item): item is { node: NonNullable<typeof item.node>; distance: number } => Boolean(item.node))
            .sort((left, right) => left.distance - right.distance || left.node.y - right.node.y);
    }, [edges, editingNodeCurrent, nodes]);
    const selectedDeactivatableNodes = useMemo(
        () => nodes.filter(node => selectedNodeIds.has(node.id) && canDeactivateNode(node)),
        [nodes, selectedNodeIds],
    );
    const selectionDeactivationAction = selectedDeactivatableNodes.length === 0
        ? null
        : shouldDeactivateNodes(selectedDeactivatableNodes) ? 'deactivate' as const : 'activate' as const;
    const canDuplicateSelection = useMemo(() => {
        if (!canCopySelection) return false;
        const selectedIds = new Set(selectedEditableNodes.map(node => node.id));
        const selectedEdges = edges.filter(edge => (
            selectedIds.has(edge.sourceNodeId) && selectedIds.has(edge.targetNodeId)
        ));
        return analyzeStructuredGraph(selectedEditableNodes, selectedEdges).valid;
    }, [canCopySelection, edges, selectedEditableNodes]);

    return (
        <>
            {contextMenu && (
                <ContextMenu
                    menu={contextMenu}
                    contextNode={contextNode}
                    canSelectAll={nodes.length > 0}
                    canCopySelection={canCopySelection}
                    canDuplicateSelection={canDuplicateSelection}
                    canDeleteSelection={canCopySelection}
                    canPasteHere={canPasteNodes}
                    selectionDeactivationAction={selectionDeactivationAction}
                    readOnly={readOnly}
                    onEditNode={canvasViewActions.editNode}
                    onEditStickyNote={canvasViewActions.editStickyNote}
                    onDuplicateNode={duplicateNode}
                    onDuplicateSelection={duplicateSelectedNodes}
                    onSelectAll={canvasViewActions.selectAllNodes}
                    onCopySelection={copySelectedNodes}
                    onToggleNodeDeactivation={toggleNodeOrSelectionDeactivation}
                    onToggleSelectionDeactivation={() => toggleNodeDeactivation(selectedNodeIds)}
                    onAddNode={() => canvasViewActions.openNodePicker({
                        x: contextMenu.worldX,
                        y: contextMenu.worldY,
                    })}
                    onAddStickyNote={addStickyNote}
                    onTidyWorkflow={canvasViewActions.reorderGraph}
                    onFocusGraph={canvasViewActions.viewportCenter}
                    onPasteHere={pasteNodesFromClipboard}
                    onDeleteNode={canvasViewActions.deleteNode}
                    onDeleteSelection={canvasViewActions.deleteSelection}
                    onClose={canvasViewActions.closeContextMenu}
                />
            )}
            {canvasMode === 'code' && (
                <CanvasCodePreview
                    generatedCode={generatedCode}
                    resolvedTheme={resolvedTheme}
                    codeSnapshot={runProgress?.codeSnapshot}
                    activeLine={runProgress?.activeLine}
                    passedLines={runProgress?.passedLines}
                    errorLine={runProgress?.errorLine}
                />
            )}
            {canvasMode === 'canvas' && showMiniMap && (
                <CanvasMiniMap
                    nodes={nodes}
                    edges={edges}
                    canvasRef={canvasRef}
                    viewport={viewport}
                    setViewport={setViewport}
                    fading={miniMapFading}
                    onHoldStart={holdMiniMap}
                    onHoldEnd={releaseMiniMap}
                />
            )}
            <CanvasControls
                zoom={viewport.zoom}
                canvasMode={canvasMode}
                pickerOpen={pickerOpen}
                selectedCount={selectedNodeIds.size}
                reorderTargetsSelection={reorderTargetsSelection}
                canDeleteSelection={selectedEditableNodes.length > 0}
                canSwapSelection={canSwapSelection}
                readOnly={readOnly}
                onCenter={canvasViewActions.viewportCenter}
                onZoomOut={canvasViewActions.zoomOut}
                onZoomIn={canvasViewActions.zoomIn}
                onReorder={canvasViewActions.reorderGraph}
                onDeleteSelection={canvasViewActions.deleteSelection}
                onSwapSelection={swapSelectedNodes}
                onAddStickyNote={canvasViewActions.handleAddStickyNote}
                onToggleMode={canvasViewActions.toggleCanvasMode}
                onTogglePicker={canvasViewActions.toggleNodePicker}
            />
            {canvasMode === 'canvas' && pickerOpen && (
                <NodePicker
                    search={search}
                    activeCategoryKey={activeCategoryKey}
                    visibleEntries={visibleEntries}
                    nodes={nodes}
                    edges={edges}
                    pendingConnectionTarget={pendingConnectionTarget}
                    pendingEdgeInsertion={pendingEdgeInsertion}
                    onSearchChange={setSearch}
                    onSelectCategory={canvasViewActions.selectNodeCategory}
                    onClose={canvasViewActions.closeNodePicker}
                    onAddNode={addNode}
                />
            )}
            {editingNodeCurrent && editingAutocompleteContext && (
                <NodeConfigModal
                    node={editingNodeCurrent}
                    inputNodes={editingConnectedNodes.inputs}
                    outputNodes={editingConnectedNodes.outputs}
                    previewNodes={editingPreviewNodes}
                    connectedOutputPorts={editingConnectedOutputPorts}
                    currentSiteUrl={editingCurrentSiteUrl}
                    flowId={flow.id}
                    latestRun={latestRun}
                    autocompleteContext={editingAutocompleteContext}
                    isFinallyNode={editingNodeIsFinally}
                    readOnly={readOnly}
                    snippetsRefreshing={snippetsRefreshing}
                    callEntries={callEntries}
                    onRefreshSnippets={refreshSnippets}
                    onClose={canvasViewActions.closeNodeConfig}
                    onUpdateValue={updateNodeValue}
                    onRenameNode={renameNode}
                    onReplaceCall={replaceNodeCall}
                    onNavigateNode={setEditingNode}
                />
            )}
        </>
    );
}
