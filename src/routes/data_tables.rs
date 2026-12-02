use laravel::prelude::*;

pub fn web(_route: &mut Router) {
    // GET    /data-tables                                         data-tables.index           DataTable\DataTableController@index
    // POST   /data-tables                                         data-tables.store           DataTable\DataTableController@store
    // DELETE /data-tables/bulk-delete                             data-tables.destroyBatch    DataTable\DataTableController@destroyBatch
    // GET    /data-tables/{dataTable}                             data-tables.show            DataTable\DataTableController@show
    // PUT    /data-tables/{dataTable}                             data-tables.update          DataTable\DataTableController@update
    // DELETE /data-tables/{dataTable}                             data-tables.destroy         DataTable\DataTableController@destroy
    // POST   /data-tables/{dataTable}/export                      data-tables.export          DataTable\DataTableController@downloadExport
    // POST   /data-tables/{dataTable}/columns                     data-tables.columns.store   DataTable\DataTableColumnController@store
    // PUT    /data-tables/{dataTable}/columns/reorder             data-tables.columns.reorder DataTable\DataTableColumnController@reorder
    // PUT    /data-tables/{dataTable}/columns/{dataTableColumn}   data-tables.columns.update  DataTable\DataTableColumnController@update
    // DELETE /data-tables/{dataTable}/columns/{dataTableColumn}   data-tables.columns.destroy DataTable\DataTableColumnController@destroy
    // GET    /data-tables/{dataTable}/rows                        data-tables.rows.index      DataTable\DataTableRowController@index
    // POST   /data-tables/{dataTable}/rows                        data-tables.rows.store      DataTable\DataTableRowController@store
    // POST   /data-tables/{dataTable}/rows/import                 data-tables.rows.import     DataTable\DataTableRowController@import
    // DELETE /data-tables/{dataTable}/rows/bulk-delete            data-tables.rows.destroyBatch DataTable\DataTableRowController@destroyBatch
    // PUT    /data-tables/{dataTable}/rows/{rowId}                data-tables.rows.update     DataTable\DataTableRowController@update
    // DELETE /data-tables/{dataTable}/rows/{rowId}                data-tables.rows.destroy    DataTable\DataTableRowController@destroy
    // GET    /flows/{flow}/data-table-resources                   flows.data-table-resources  DataTable\DataTableResourceController (invokable)
}
